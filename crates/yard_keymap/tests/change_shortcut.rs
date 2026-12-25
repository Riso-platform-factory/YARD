//! Listing the shortcuts and changing them in `keymap.json`: `shortcuts` and
//! `change_shortcut`, each against a real file in a temporary directory.

use gpui::{InteractiveElement, IntoElement, Styled, TestAppContext};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, ChangeOutcome, Shortcut, ShortcutBinding, ShortcutChange,
    ShortcutError, change_shortcut, load_user_keymap, rebuild_bindings_with_mapper,
    register_bindings, shortcuts, watch_user_keymap,
};

gpui::actions!(keymap_test, [Ping, Pong, Zap, Note, Idle]);

#[derive(Clone, PartialEq, Debug, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace = keymap_test)]
struct WithInput {
    value: String,
}

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = keymap_test, deprecated_aliases = ["keymap_test::OldRenamed"])]
struct Renamed;

const PING: &str = "keymap_test::Ping";
const PONG: &str = "keymap_test::Pong";
const ZAP: &str = "keymap_test::Zap";
const NOTE: &str = "keymap_test::Note";
const IDLE: &str = "keymap_test::Idle";
const WITH_INPUT: &str = "keymap_test::WithInput";
const RENAMED: &str = "keymap_test::Renamed";
const OLD_RENAMED: &str = "keymap_test::OldRenamed";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-change-{}-{}-{nanos:x}",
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

/// A default binding from `source`, built with key equivalents as every
/// default is.
fn default_key(
    keys: &str,
    action: impl gpui::Action,
    context: Option<&str>,
    source: BindingSource,
) -> BindingSpec {
    BindingSpec::new(keys, Box::new(action), context, source)
}

/// A default binding taken exactly as written, without key equivalents.
fn exact_default_key(keys: &str, action: impl gpui::Action, context: Option<&str>) -> BindingSpec {
    let mut spec = default_key(keys, action, context, BindingSource::Shell);
    spec.use_key_equivalents = false;
    spec
}

/// No binding.
fn none() -> Vec<ShortcutBinding> {
    Vec::new()
}

/// A binding as `shortcuts` lists it, with no conflict.
fn binding(keys: &str, context: Option<&str>, source: BindingSource) -> ShortcutBinding {
    ShortcutBinding {
        keys: keys.to_owned(),
        context: context.map(str::to_owned),
        source,
        conflicts: Vec::new(),
    }
}

/// Registers `defaults` and loads `path` over them.
fn setup(cx: &mut TestAppContext, defaults: Vec<BindingSpec>, path: &Path) {
    cx.update(|cx| {
        register_bindings(cx, defaults);
        load_user_keymap(cx, path);
    });
}

/// Loads `path` again, as the watcher does after a change.
fn reload(cx: &mut TestAppContext, path: &Path) {
    cx.update(|cx| {
        load_user_keymap(cx, path);
    });
}

fn shortcut(cx: &TestAppContext, action: &str) -> Shortcut {
    let all = cx.read(shortcuts);
    let mut matching = all.into_iter().filter(|shortcut| shortcut.action == action);
    let found = matching
        .next()
        .unwrap_or_else(|| panic!("no shortcut for {action}"));
    assert!(
        matching.next().is_none(),
        "{action} is listed more than once"
    );
    found
}

/// The binding of `action` on `keys` in `context` that `shortcuts` lists.
fn bound(cx: &TestAppContext, action: &str, keys: &str, context: Option<&str>) -> ShortcutBinding {
    let shortcut = shortcut(cx, action);
    shortcut
        .bindings
        .iter()
        .find(|binding| binding.keys == keys && binding.context.as_deref() == context)
        .cloned()
        .unwrap_or_else(|| panic!("no binding {keys} in {context:?} for {action}: {shortcut:#?}"))
}

fn change(
    cx: &mut TestAppContext,
    path: &Path,
    change: ShortcutChange,
) -> Result<ChangeOutcome, ShortcutError> {
    cx.update(|cx| change_shortcut(cx, path, change))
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

fn remove(action: &str, binding: ShortcutBinding) -> ShortcutChange {
    ShortcutChange::Remove {
        action: action.to_owned(),
        binding,
    }
}

fn restore(action: &str) -> ShortcutChange {
    ShortcutChange::Restore {
        action: action.to_owned(),
    }
}

fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("the written file is not JSON ({error}): {bytes:?}"))
}

/// Asserts that `actual` is `expected` as parsed JSON and in the same order,
/// sections and object keys alike.
fn assert_json(actual: &Value, expected: &Value) {
    assert_eq!(actual, expected);
    assert_eq!(
        serde_json::to_string(actual).unwrap(),
        serde_json::to_string(expected).unwrap(),
        "same content, but the order differs"
    );
}

fn assert_file(path: &Path, expected: &Value) {
    assert_json(&read_json(path), expected);
}

/// The file with every empty `bindings` or `unbind` object taken out, for
/// comparing a section whose last entry went: whether its empty map stays is
/// the writer's choice.
fn without_empty_maps(file: &Value) -> Value {
    let mut file = file.clone();
    for section in file.as_array_mut().unwrap() {
        if let Some(section) = section.as_object_mut() {
            section.retain(|key, value| {
                !(matches!(key.as_str(), "bindings" | "unbind")
                    && value.as_object().is_some_and(|map| map.is_empty()))
            });
        }
    }
    file
}

/// One entry of the file: a binding or an unbind, with its section's
/// context and key-equivalent policy.
#[derive(Debug)]
struct Entry {
    context: Option<String>,
    use_key_equivalents: bool,
    field: String,
    keys: String,
    action: Value,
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
        let use_key_equivalents = section.get("use_key_equivalents") == Some(&Value::Bool(true));
        for field in ["unbind", "bindings"] {
            let Some(map) = section.get(field).and_then(Value::as_object) else {
                continue;
            };
            for (keys, action) in map {
                entries.push(Entry {
                    context: context.clone(),
                    use_key_equivalents,
                    field: field.to_owned(),
                    keys: keys.clone(),
                    action: action.clone(),
                });
            }
        }
    }
    entries
}

/// The one `field` entry of `action` on `keys` in `context`.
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

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

// --- 1. Listing ---------------------------------------------------------

#[gpui::test]
fn shortcuts_lists_every_action_with_its_bindings_and_their_sources(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Shell", "bindings": {"ctrl-z": "keymap_test::Zap"}},
            {"context": "Shell", "use_key_equivalents": true, "unbind": {"ctrl-p": "keymap_test::Pong"}}
        ]"#,
    )
    .unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-p", Pong, Some("Shell"), BindingSource::Ui),
            default_key(
                "ctrl-k ctrl-n",
                Note,
                Some("Shell"),
                BindingSource::Extension("notes".into()),
            ),
        ],
        &path,
    );

    // An action with a name in the palette and no binding is listed with none.
    let idle = shortcut(cx, IDLE);
    assert!(!idle.title.trim().is_empty(), "no title for {idle:#?}");
    assert_eq!(idle.bindings, none());
    assert_eq!(idle.removed_defaults, none());

    let ping = shortcut(cx, PING);
    assert!(!ping.title.trim().is_empty(), "no title for {ping:#?}");
    assert_eq!(
        ping.bindings,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );
    assert_eq!(ping.removed_defaults, none());

    let note = shortcut(cx, NOTE);
    assert_eq!(
        note.bindings,
        [binding(
            "ctrl-k ctrl-n",
            Some("Shell"),
            BindingSource::Extension("notes".into())
        )]
    );
    assert_eq!(note.removed_defaults, none());

    let zap = shortcut(cx, ZAP);
    assert_eq!(
        zap.bindings,
        [binding("ctrl-z", Some("Shell"), BindingSource::User)]
    );
    assert_eq!(zap.removed_defaults, none());

    // The user's `unbind` takes the default out of the bindings in effect and
    // lists it as removed.
    let pong = shortcut(cx, PONG);
    assert_eq!(pong.bindings, none());
    assert_eq!(
        pong.removed_defaults,
        [binding("ctrl-p", Some("Shell"), BindingSource::Ui)]
    );

    // An `unbind` is not an action of its own, and neither is `null`.
    let all = cx.read(shortcuts);
    for hidden in ["zed::Unbind", "zed::NoAction"] {
        assert!(
            all.iter().all(|shortcut| shortcut.action != hidden),
            "{hidden} is listed: {all:#?}"
        );
    }
}

// --- 2. Conflicts ---------------------------------------------------------

#[gpui::test]
fn bindings_on_the_same_keys_and_context_name_each_other_and_never_block(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-a", Pong, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-b", Ping, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-b", Pong, Some("Other"), BindingSource::Shell),
        ],
        &path,
    );

    assert_eq!(
        bound(cx, PING, "ctrl-a", Some("Shell")).conflicts,
        [PONG.to_owned()]
    );
    assert_eq!(
        bound(cx, PONG, "ctrl-a", Some("Shell")).conflicts,
        [PING.to_owned()]
    );
    // The same keys in another context are no conflict.
    assert_eq!(
        bound(cx, PING, "ctrl-b", Some("Shell")).conflicts,
        Vec::<String>::new()
    );
    assert_eq!(
        bound(cx, PONG, "ctrl-b", Some("Other")).conflicts,
        Vec::<String>::new()
    );

    // A Set that conflicts is written all the same.
    assert_eq!(
        change(cx, &path, set(ZAP, Some("Shell"), "ctrl-a", None)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    the_entry(&entries(&file), "bindings", Some("Shell"), "ctrl-a", ZAP);
    reload(cx, &path);
    assert_eq!(
        sorted(bound(cx, ZAP, "ctrl-a", Some("Shell")).conflicts),
        [PING.to_owned(), PONG.to_owned()]
    );
    assert_eq!(
        sorted(bound(cx, PING, "ctrl-a", Some("Shell")).conflicts),
        [PONG.to_owned(), ZAP.to_owned()]
    );
}

// --- 3. Set on a default ----------------------------------------------------

#[gpui::test]
fn set_on_a_default_adds_a_user_binding_and_an_unbind_with_the_defaults_policy(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            exact_default_key("ctrl-b", Pong, Some("Shell")),
            default_key("ctrl-k ctrl-z", Zap, None, BindingSource::Ui),
        ],
        &path,
    );

    let default = bound(cx, PING, "ctrl-a", Some("Shell"));
    assert_eq!(
        change(cx, &path, set(PING, Some("Shell"), "ctrl-y", Some(default))),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 2, "{written:#?}");
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", PING);
    // The unbind keeps the default's keys as declared, and its key
    // equivalents, so that it still matches on another layout.
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);
    assert!(unbind.use_key_equivalents, "{written:#?}");

    // A default taken exactly as written gets an unbind taken the same way.
    reload(cx, &path);
    let exact = bound(cx, PONG, "ctrl-b", Some("Shell"));
    assert_eq!(
        change(cx, &path, set(PONG, Some("Shell"), "ctrl-c", Some(exact))),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    the_entry(&written, "bindings", Some("Shell"), "ctrl-c", PONG);
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-b", PONG);
    assert!(!unbind.use_key_equivalents, "{written:#?}");
    // The first change is still there.
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", PING);
    the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);

    // Two-key shortcuts and the global context are written as keymap.json
    // writes them.
    reload(cx, &path);
    let chord = bound(cx, ZAP, "ctrl-k ctrl-z", None);
    assert_eq!(
        change(cx, &path, set(ZAP, None, "ctrl-k ctrl-x", Some(chord))),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    the_entry(&written, "bindings", None, "ctrl-k ctrl-x", ZAP);
    let unbind = the_entry(&written, "unbind", None, "ctrl-k ctrl-z", ZAP);
    assert!(unbind.use_key_equivalents, "{written:#?}");
    assert_eq!(written.len(), 6, "{written:#?}");

    // Every change is in effect after a reload.
    reload(cx, &path);
    let ping = shortcut(cx, PING);
    assert_eq!(
        ping.bindings,
        [binding("ctrl-y", Some("Shell"), BindingSource::User)]
    );
    assert_eq!(
        ping.removed_defaults,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );
    let zap = shortcut(cx, ZAP);
    assert_eq!(
        zap.bindings,
        [binding("ctrl-k ctrl-x", None, BindingSource::User)]
    );
    assert_eq!(
        zap.removed_defaults,
        [binding("ctrl-k ctrl-z", None, BindingSource::Ui)]
    );
}

#[gpui::test]
fn set_on_a_default_to_its_own_keys_writes_no_unbind(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-a",
            Ping,
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );

    let default = bound(cx, PING, "ctrl-a", Some("Shell"));
    let outcome = change(cx, &path, set(PING, Some("Shell"), "ctrl-a", Some(default)));
    assert!(
        matches!(
            outcome,
            Ok(ChangeOutcome::Written | ChangeOutcome::Unchanged)
        ),
        "{outcome:?}"
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert!(
        written.iter().all(|entry| entry.field != "unbind"),
        "{written:#?}"
    );
    reload(cx, &path);
    let ping = shortcut(cx, PING);
    assert!(
        ping.bindings
            .iter()
            .any(|binding| binding.keys == "ctrl-a" && binding.context.as_deref() == Some("Shell")),
        "{ping:#?}"
    );
    assert_eq!(ping.removed_defaults, none());
}

// --- 4. Set on a user binding -------------------------------------------------

#[gpui::test]
fn set_on_a_user_binding_edits_that_entry_in_place(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Shell", "bindings": {"ctrl-b": "keymap_test::Pong", "ctrl-c": "keymap_test::Ping", "ctrl-d": "keymap_test::Zap"}},
            {"context": "Other", "bindings": {"ctrl-c": "keymap_test::Ping"}},
            {"bindings": {"ctrl-e": "keymap_test::Pong"}}
        ]"#,
    )
    .unwrap();
    setup(cx, Vec::new(), &path);

    let user = bound(cx, PING, "ctrl-c", Some("Shell"));
    assert_eq!(user.source, BindingSource::User);
    assert_eq!(
        change(cx, &path, set(PING, Some("Shell"), "ctrl-y", Some(user))),
        Ok(ChangeOutcome::Written)
    );
    // The entry keeps its place in its section; the same keys in another
    // context, the other entries, and the sections keep theirs.
    assert_file(
        &path,
        &json!([
            {"context": "Shell", "bindings": {"ctrl-b": PONG, "ctrl-y": PING, "ctrl-d": ZAP}},
            {"context": "Other", "bindings": {"ctrl-c": PING}},
            {"bindings": {"ctrl-e": PONG}}
        ]),
    );

    // A two-key shortcut in the global context, in place too.
    reload(cx, &path);
    let global = bound(cx, PONG, "ctrl-e", None);
    assert_eq!(
        change(cx, &path, set(PONG, None, "ctrl-k ctrl-e", Some(global))),
        Ok(ChangeOutcome::Written)
    );
    assert_file(
        &path,
        &json!([
            {"context": "Shell", "bindings": {"ctrl-b": PONG, "ctrl-y": PING, "ctrl-d": ZAP}},
            {"context": "Other", "bindings": {"ctrl-c": PING}},
            {"bindings": {"ctrl-k ctrl-e": PONG}}
        ]),
    );
}

// --- 5. Remove ------------------------------------------------------------------

#[gpui::test]
fn removing_a_default_adds_an_unbind(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            exact_default_key("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );

    let default = bound(cx, PING, "ctrl-a", Some("Shell"));
    assert_eq!(
        change(cx, &path, remove(PING, default)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 1, "{written:#?}");
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);
    assert!(unbind.use_key_equivalents, "{written:#?}");

    let exact = bound(cx, PONG, "ctrl-b", Some("Shell"));
    assert_eq!(
        change(cx, &path, remove(PONG, exact)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 2, "{written:#?}");
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-b", PONG);
    assert!(!unbind.use_key_equivalents, "{written:#?}");
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);
    assert!(unbind.use_key_equivalents, "{written:#?}");

    reload(cx, &path);
    let ping = shortcut(cx, PING);
    assert_eq!(ping.bindings, none());
    assert_eq!(
        ping.removed_defaults,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );
}

#[gpui::test]
fn removing_a_user_binding_deletes_it_and_a_section_left_empty_goes(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Alone", "use_key_equivalents": true, "bindings": {"ctrl-b": "keymap_test::Ping"}},
            {"context": "Shared", "bindings": {"ctrl-c": "keymap_test::Ping", "ctrl-d": "keymap_test::Pong"}},
            {"context": "WithUnbind", "unbind": {"ctrl-e": "keymap_test::Pong"}, "bindings": {"ctrl-f": "keymap_test::Ping"}},
            {"context": "WithNote", "note": "mine", "bindings": {"ctrl-g": "keymap_test::Ping"}},
            {"bindings": {"ctrl-h": "keymap_test::Zap"}}
        ]"#,
    )
    .unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-e",
            Pong,
            Some("WithUnbind"),
            BindingSource::Shell,
        )],
        &path,
    );

    // The section's only entry: the section goes, context and policy too.
    let alone = bound(cx, PING, "ctrl-b", Some("Alone"));
    assert_eq!(
        change(cx, &path, remove(PING, alone)),
        Ok(ChangeOutcome::Written)
    );
    assert_file(
        &path,
        &json!([
            {"context": "Shared", "bindings": {"ctrl-c": PING, "ctrl-d": PONG}},
            {"context": "WithUnbind", "unbind": {"ctrl-e": PONG}, "bindings": {"ctrl-f": PING}},
            {"context": "WithNote", "note": "mine", "bindings": {"ctrl-g": PING}},
            {"bindings": {"ctrl-h": ZAP}}
        ]),
    );

    // One entry of several: only that entry goes.
    reload(cx, &path);
    let shared = bound(cx, PING, "ctrl-c", Some("Shared"));
    assert_eq!(
        change(cx, &path, remove(PING, shared)),
        Ok(ChangeOutcome::Written)
    );
    assert_file(
        &path,
        &json!([
            {"context": "Shared", "bindings": {"ctrl-d": PONG}},
            {"context": "WithUnbind", "unbind": {"ctrl-e": PONG}, "bindings": {"ctrl-f": PING}},
            {"context": "WithNote", "note": "mine", "bindings": {"ctrl-g": PING}},
            {"bindings": {"ctrl-h": ZAP}}
        ]),
    );

    // A section with an unbind, or with a key YARD does not know, stays.
    reload(cx, &path);
    let with_unbind = bound(cx, PING, "ctrl-f", Some("WithUnbind"));
    assert_eq!(
        change(cx, &path, remove(PING, with_unbind)),
        Ok(ChangeOutcome::Written)
    );
    reload(cx, &path);
    let with_note = bound(cx, PING, "ctrl-g", Some("WithNote"));
    assert_eq!(
        change(cx, &path, remove(PING, with_note)),
        Ok(ChangeOutcome::Written)
    );
    assert_json(
        &without_empty_maps(&read_json(&path)),
        &json!([
            {"context": "Shared", "bindings": {"ctrl-d": PONG}},
            {"context": "WithUnbind", "unbind": {"ctrl-e": PONG}},
            {"context": "WithNote", "note": "mine"},
            {"bindings": {"ctrl-h": ZAP}}
        ]),
    );
    reload(cx, &path);
    assert_eq!(shortcut(cx, PING).bindings, none());
}

// --- 6. Restore -------------------------------------------------------------------

#[gpui::test]
fn restore_removes_the_actions_bindings_and_unbinds_everywhere_and_nothing_else(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Shell", "bindings": {"ctrl-b": "keymap_test::Ping", "ctrl-c": "keymap_test::Pong"}},
            {"context": "Shell", "use_key_equivalents": true, "unbind": {"ctrl-a": "keymap_test::Ping", "ctrl-p": "keymap_test::Pong"}},
            {"context": "Other", "note": "keep", "bindings": {"ctrl-d": "keymap_test::Ping"}, "unbind": {"ctrl-e": "keymap_test::Zap"}},
            {"bindings": {"ctrl-f": "keymap_test::Zap", "ctrl-g": "keymap_test::Ping"}}
        ]"#,
    )
    .unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-p", Pong, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-e", Zap, Some("Other"), BindingSource::Shell),
        ],
        &path,
    );
    assert_eq!(
        shortcut(cx, PING).removed_defaults,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );

    assert_eq!(change(cx, &path, restore(PING)), Ok(ChangeOutcome::Written));
    assert_json(
        &without_empty_maps(&read_json(&path)),
        &json!([
            {"context": "Shell", "bindings": {"ctrl-c": PONG}},
            {"context": "Shell", "use_key_equivalents": true, "unbind": {"ctrl-p": PONG}},
            {"context": "Other", "note": "keep", "unbind": {"ctrl-e": ZAP}},
            {"bindings": {"ctrl-f": ZAP}}
        ]),
    );

    // The action is back to its defaults; the others are as they were.
    reload(cx, &path);
    let ping = shortcut(cx, PING);
    assert_eq!(
        ping.bindings,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );
    assert_eq!(ping.removed_defaults, none());
    let pong = shortcut(cx, PONG);
    assert_eq!(
        pong.bindings,
        [binding("ctrl-c", Some("Shell"), BindingSource::User)]
    );
    assert_eq!(
        pong.removed_defaults,
        [binding("ctrl-p", Some("Shell"), BindingSource::Shell)]
    );
}

#[gpui::test]
fn restore_of_an_action_the_file_does_not_mention_leaves_it_byte_for_byte(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let bytes = b"[ {\"bindings\":{ \"ctrl-c\" : \"keymap_test::Pong\" }} ]\n".to_vec();
    fs::write(&path, &bytes).unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-a",
            Ping,
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );

    assert_eq!(
        change(cx, &path, restore(PING)),
        Ok(ChangeOutcome::Unchanged)
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);

    // No file: nothing to restore, and no file is created.
    let missing = temp.path().join("missing").join("keymap.json");
    assert_eq!(
        change(cx, &missing, restore(PING)),
        Ok(ChangeOutcome::Unchanged)
    );
    assert!(!missing.exists());
}

// --- 7. What the file keeps ----------------------------------------------------------

#[gpui::test]
fn the_file_keeps_its_sections_contexts_unknown_keys_and_other_entries(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let original = json!([
        {"note": "only keys YARD does not know", "meta": {"z": 1, "a": [2, 1]}},
        {"context": "Shell", "zeta": [3, 2, 1], "bindings": {"ctrl-c": PONG, "ctrl-b": ZAP}, "alpha": {"y": true, "b": null}},
        {"context": "Editor && mode == full", "use_key_equivalents": true, "unbind": {"ctrl-x": ZAP}},
        {"bindings": {"ctrl-q": PONG, "ctrl-r": null}}
    ]);
    fs::write(&path, serde_json::to_vec_pretty(&original).unwrap()).unwrap();
    setup(cx, Vec::new(), &path);

    // A new binding in a context no section has: every section before stays
    // as it was, in its place.
    assert_eq!(
        change(cx, &path, set(PING, Some("Fresh"), "ctrl-y", None)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let sections = file.as_array().unwrap();
    let kept = original.as_array().unwrap();
    assert!(sections.len() > kept.len(), "{file:#}");
    assert_json(&Value::Array(sections[..kept.len()].to_vec()), &original);
    let added = entries(&Value::Array(sections[kept.len()..].to_vec()));
    assert_eq!(added.len(), 1, "{added:#?}");
    the_entry(&added, "bindings", Some("Fresh"), "ctrl-y", PING);

    // Changing another action's entry changes that entry only.
    reload(cx, &path);
    let zap = bound(cx, ZAP, "ctrl-b", Some("Shell"));
    assert_eq!(
        change(cx, &path, set(ZAP, Some("Shell"), "ctrl-n", Some(zap))),
        Ok(ChangeOutcome::Written)
    );
    let mut expected = file.clone();
    expected[1] = json!(
        {"context": "Shell", "zeta": [3, 2, 1], "bindings": {"ctrl-c": PONG, "ctrl-n": ZAP}, "alpha": {"y": true, "b": null}}
    );
    assert_file(&path, &expected);
}

// --- 8. No file yet -------------------------------------------------------------------

#[gpui::test]
fn a_change_without_a_file_creates_it_and_its_directory(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("config").join("keymap.json");
    setup(
        cx,
        vec![default_key(
            "ctrl-a",
            Ping,
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );

    assert_eq!(
        change(cx, &path, set(PONG, Some("Shell"), "ctrl-y", None)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 1, "{written:#?}");
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", PONG);

    let other = temp.path().join("other").join("keymap.json");
    let default = bound(cx, PING, "ctrl-a", Some("Shell"));
    assert_eq!(
        change(cx, &other, remove(PING, default)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&other);
    let written = entries(&file);
    assert_eq!(written.len(), 1, "{written:#?}");
    let unbind = the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);
    assert!(unbind.use_key_equivalents);
}

// --- 9. A broken file ------------------------------------------------------------------

#[gpui::test]
fn a_broken_file_is_refused_and_stays_byte_for_byte(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-a",
            Ping,
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );
    let default = bound(cx, PING, "ctrl-a", Some("Shell"));

    for content in [
        "[{\"bindings\": {\"ctrl-b\": \"keymap_test::Pong\"}\n",
        "not json",
        r#"{"bindings": {"ctrl-b": "keymap_test::Pong"}}"#,
    ] {
        fs::write(&path, content).unwrap();
        for attempt in [
            set(PING, Some("Shell"), "ctrl-y", Some(default.clone())),
            set(PONG, None, "ctrl-y", None),
            remove(PING, default.clone()),
            restore(PING),
        ] {
            let outcome = change(cx, &path, attempt.clone());
            match &outcome {
                Err(ShortcutError::Unreadable(reason)) => {
                    assert!(!reason.trim().is_empty(), "no reason for {content:?}")
                }
                _ => panic!("{attempt:?} on {content:?} gave {outcome:?}"),
            }
            assert_eq!(fs::read(&path).unwrap(), content.as_bytes());
        }
    }
}

// --- 11. Mode and symbolic links ------------------------------------------------------------

#[cfg(unix)]
#[gpui::test]
fn a_write_keeps_the_files_mode(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;

    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    setup(cx, Vec::new(), &path);

    assert_eq!(
        change(cx, &path, set(PING, Some("Shell"), "ctrl-y", None)),
        Ok(ChangeOutcome::Written)
    );
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "mode became {mode:o}");
    the_entry(
        &entries(&read_json(&path)),
        "bindings",
        Some("Shell"),
        "ctrl-y",
        PING,
    );
}

#[cfg(unix)]
#[gpui::test]
fn a_symbolic_link_stays_a_link_and_its_target_gets_the_change(cx: &mut TestAppContext) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let temp = TempDir::new();
    let target = temp.path().join("dotfiles").join("yard-keys.json");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, "[]").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let path = temp.path().join("keymap.json");
    symlink(Path::new("dotfiles").join("yard-keys.json"), &path).unwrap();
    setup(cx, Vec::new(), &path);

    assert_eq!(
        change(cx, &path, set(PING, Some("Shell"), "ctrl-y", None)),
        Ok(ChangeOutcome::Written)
    );
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(
        fs::read_link(&path).unwrap(),
        Path::new("dotfiles").join("yard-keys.json")
    );
    the_entry(
        &entries(&read_json(&target)),
        "bindings",
        Some("Shell"),
        "ctrl-y",
        PING,
    );
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "mode became {mode:o}");
}

// --- 12. In effect through the reload -------------------------------------------------------

/// Counts of each test action's handler calls.
#[derive(Clone)]
struct Counts {
    pings: Rc<Cell<usize>>,
    pongs: Rc<Cell<usize>>,
}

impl Counts {
    fn new() -> Self {
        Self {
            pings: Rc::new(Cell::new(0)),
            pongs: Rc::new(Cell::new(0)),
        }
    }
}

/// A view whose focused element has the `Shell` key context and counts a call
/// to each test action.
struct TestView {
    focus_handle: gpui::FocusHandle,
    counts: Counts,
}

impl gpui::Render for TestView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let pings = self.counts.pings.clone();
        let pongs = self.counts.pongs.clone();
        gpui::div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(move |_: &Ping, _, _| pings.set(pings.get() + 1))
            .on_action(move |_: &Pong, _, _| pongs.set(pongs.get() + 1))
    }
}

/// Registers `defaults`, loads `path` over them, starts watching it, and
/// opens a window whose focused element has the `Shell` context.
fn watch_user_keys<'a>(
    cx: &'a mut TestAppContext,
    counts: &Counts,
    defaults: Vec<BindingSpec>,
    path: &Path,
) -> &'a mut gpui::VisualTestContext {
    cx.update(|cx| {
        register_bindings(cx, defaults);
        load_user_keymap(cx, path);
        watch_user_keymap(cx, path.to_path_buf());
    });
    let (view, visual) = cx.add_window_view({
        let counts = counts.clone();
        move |_, cx| TestView {
            focus_handle: cx.focus_handle(),
            counts,
        }
    });
    let focus_handle = visual.update(|_, cx| view.read(cx).focus_handle.clone());
    visual.update(|window, cx| {
        window.focus(&focus_handle, cx);
        window.activate_window();
    });
    visual
}

/// Advances the test clock one second, lets the once-a-second check run, and
/// draws a frame.
fn a_second_passes(executor: &gpui::BackgroundExecutor, visual: &mut gpui::VisualTestContext) {
    executor.advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn a_change_is_in_effect_after_the_same_reload_as_an_outside_edit(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    let executor = cx.executor();
    let counts = Counts::new();
    let visual = watch_user_keys(
        cx,
        &counts,
        vec![
            default_key("ctrl-a", Ping, Some("Shell"), BindingSource::Shell),
            default_key("ctrl-b", Pong, Some("Shell"), BindingSource::Shell),
        ],
        &path,
    );
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);

    let default = bound(visual, PING, "ctrl-a", Some("Shell"));
    let outcome = visual.update(|_, cx| {
        change_shortcut(cx, &path, set(PING, Some("Shell"), "ctrl-y", Some(default)))
    });
    assert_eq!(outcome, Ok(ChangeOutcome::Written));
    a_second_passes(&executor, visual);

    visual.simulate_keystrokes("ctrl-y");
    assert_eq!(counts.pings.get(), 2);
    // The default's keys no longer run it; the other default still works.
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 2);
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);

    let ping = shortcut(visual, PING);
    assert_eq!(
        ping.bindings,
        [binding("ctrl-y", Some("Shell"), BindingSource::User)]
    );
    assert_eq!(
        ping.removed_defaults,
        [binding("ctrl-a", Some("Shell"), BindingSource::Shell)]
    );

    // A Restore is in effect the same way.
    let outcome = visual.update(|_, cx| change_shortcut(cx, &path, restore(PING)));
    assert_eq!(outcome, Ok(ChangeOutcome::Written));
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 3);
    visual.simulate_keystrokes("ctrl-y");
    assert_eq!(counts.pings.get(), 3);
}

// --- 13. A layout change -------------------------------------------------------------------

/// A layout whose key at the US `[` types `ö`, for bindings with key
/// equivalents.
fn map_bracket(keystroke: gpui::Keystroke, use_key_equivalents: bool) -> gpui::KeybindingKeystroke {
    let mut binding = gpui::KeybindingKeystroke::from_keystroke(keystroke);
    if use_key_equivalents && binding.key() == "[" {
        binding.set_key("ö".into());
    }
    binding
}

type LiveBindings = Vec<(Option<String>, Vec<String>)>;

fn live(cx: &TestAppContext, action: &dyn gpui::Action) -> LiveBindings {
    cx.read(|cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(action)
            .map(|binding| {
                (
                    binding.predicate().map(|predicate| predicate.to_string()),
                    binding
                        .keystrokes()
                        .iter()
                        .map(|key| key.key().to_owned())
                        .collect(),
                )
            })
            .collect()
    })
}

#[gpui::test]
fn an_unbind_written_for_a_default_still_removes_it_on_another_layout(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();
    setup(
        cx,
        vec![
            default_key("ctrl-[", Ping, Some("Mapped"), BindingSource::Shell),
            default_key("ctrl-[", Pong, Some("Changed"), BindingSource::Shell),
        ],
        &path,
    );

    let ping = bound(cx, PING, "ctrl-[", Some("Mapped"));
    assert_eq!(
        change(cx, &path, remove(PING, ping)),
        Ok(ChangeOutcome::Written)
    );
    let pong = bound(cx, PONG, "ctrl-[", Some("Changed"));
    assert_eq!(
        change(cx, &path, set(PONG, Some("Changed"), "ctrl-y", Some(pong))),
        Ok(ChangeOutcome::Written)
    );
    reload(cx, &path);
    assert_eq!(live(cx, &Ping), LiveBindings::new());
    assert_eq!(
        live(cx, &Pong),
        [(Some("Changed".to_owned()), vec!["y".to_owned()])]
    );

    // On a layout where the default's keys become `ctrl-ö`, the unbinds
    // follow them.
    cx.update(|cx| rebuild_bindings_with_mapper(cx, &map_bracket));
    assert_eq!(live(cx, &Ping), LiveBindings::new());
    assert_eq!(
        live(cx, &Pong),
        [(Some("Changed".to_owned()), vec!["y".to_owned()])]
    );
    assert_eq!(shortcut(cx, PING).bindings, none());
}

// --- 14. Second review findings ------------------------------------------------------------

#[gpui::test]
fn removed_defaults_ignores_whether_a_null_mask_comes_before_or_after_unbind(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let unbind =
        r#"{"context":"Shell","use_key_equivalents":true,"unbind":{"ctrl-a":"keymap_test::Ping"}}"#;
    let null = r#"{"bindings":{"ctrl-a":null}}"#;

    cx.update(|cx| {
        register_bindings(
            cx,
            vec![default_key(
                "ctrl-a",
                Ping,
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
    });

    for content in [format!("[{unbind},{null}]"), format!("[{null},{unbind}]")] {
        fs::write(&path, &content).unwrap();
        reload(cx, &path);
        let ping = shortcut(cx, PING);
        assert_eq!(ping.bindings, none(), "for {content}");
        assert_eq!(
            ping.removed_defaults,
            [binding("ctrl-a", Some("Shell"), BindingSource::Shell)],
            "for {content}"
        );
    }
}

#[gpui::test]
fn unreadable_error_never_quotes_the_file_content(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    setup(cx, Vec::new(), &path);

    for (content, secret) in [
        (r#""secret-file-content""#, "secret-file-content"),
        ("123456", "123456"),
        ("true", "true"),
    ] {
        fs::write(&path, content).unwrap();
        let outcome = change(cx, &path, set(PING, Some("Shell"), "ctrl-y", None));
        match outcome {
            Err(ShortcutError::Unreadable(reason)) => {
                assert!(!reason.trim().is_empty(), "empty reason for {content}");
                assert!(
                    !reason.contains(secret),
                    "reason quoted {secret:?} for {content}: {reason:?}"
                );
            }
            other => panic!("expected Unreadable for {content}, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), content.as_bytes());
    }
}

#[gpui::test]
fn an_action_requiring_input_refuses_set_but_allows_remove_and_restore(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let initial = b"[]\n";
    fs::write(&path, initial).unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-i",
            WithInput {
                value: "default".into(),
            },
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );

    let default = bound(cx, WITH_INPUT, "ctrl-i", Some("Shell"));
    assert_eq!(
        change(
            cx,
            &path,
            set(WITH_INPUT, Some("Shell"), "ctrl-y", Some(default.clone()))
        ),
        Err(ShortcutError::NeedsInput)
    );
    assert_eq!(fs::read(&path).unwrap(), initial);

    assert_eq!(
        change(cx, &path, set(WITH_INPUT, Some("Shell"), "ctrl-z", None)),
        Err(ShortcutError::NeedsInput)
    );
    assert_eq!(fs::read(&path).unwrap(), initial);

    assert_eq!(
        change(cx, &path, remove(WITH_INPUT, default)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 1, "{written:#?}");
    the_entry(&written, "unbind", Some("Shell"), "ctrl-i", WITH_INPUT);

    assert_eq!(
        change(cx, &path, restore(WITH_INPUT)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    assert!(entries(&file).is_empty(), "{file:#}");
}

#[gpui::test]
fn old_action_names_act_on_entries_of_the_current_name(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Shell", "bindings": {"ctrl-b": "keymap_test::Renamed"}},
            {"context": "Shell", "use_key_equivalents": true, "unbind": {"ctrl-a": "keymap_test::Renamed"}}
        ]"#,
    )
    .unwrap();
    setup(
        cx,
        vec![default_key(
            "ctrl-a",
            Renamed,
            Some("Shell"),
            BindingSource::Shell,
        )],
        &path,
    );

    // Set replacing an existing user binding using the deprecated name edits
    // the current name's entry in place and writes the current name.
    let user = bound(cx, RENAMED, "ctrl-b", Some("Shell"));
    assert_eq!(
        change(
            cx,
            &path,
            set(OLD_RENAMED, Some("Shell"), "ctrl-y", Some(user))
        ),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 2, "{written:#?}");
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", RENAMED);
    the_entry(&written, "unbind", Some("Shell"), "ctrl-a", RENAMED);

    // Set adding a new binding with the deprecated name writes the current name.
    assert_eq!(
        change(cx, &path, set(OLD_RENAMED, Some("Shell"), "ctrl-z", None)),
        Ok(ChangeOutcome::Written)
    );
    reload(cx, &path);
    let added = bound(cx, RENAMED, "ctrl-z", Some("Shell"));
    assert_eq!(
        change(cx, &path, remove(OLD_RENAMED, added)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 2, "{written:#?}");
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", RENAMED);
    the_entry(&written, "unbind", Some("Shell"), "ctrl-a", RENAMED);

    // Restore with the deprecated name removes the current name's binding and
    // unbind entries.
    assert_eq!(
        change(cx, &path, restore(OLD_RENAMED)),
        Ok(ChangeOutcome::Written)
    );
    let file = read_json(&path);
    assert!(entries(&file).is_empty(), "{file:#}");
}

#[gpui::test]
fn duplicate_keys_keep_only_the_last_entry_when_another_action_is_set(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"bindings":{"ctrl-a":"keymap_test::Ping","ctrl-a":"keymap_test::Pong"}}]"#,
    )
    .unwrap();
    setup(cx, Vec::new(), &path);

    assert_eq!(
        change(cx, &path, set(ZAP, None, "ctrl-z", None)),
        Ok(ChangeOutcome::Written)
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains(PING),
        "duplicate shadowed entry survived in {text}"
    );
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 2, "{written:#?}");
    the_entry(&written, "bindings", None, "ctrl-a", PONG);
    the_entry(&written, "bindings", None, "ctrl-z", ZAP);
}
