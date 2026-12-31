//! Logging of `change_shortcut`: the `shortcut-change` group at `info` with
//! `kind`, the `debug` `written` / `refused` lines, and no path, file name, or
//! file content anywhere in the captured output.

use gpui::TestAppContext;
use std::{
    collections::{BTreeMap, BTreeSet},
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

gpui::actions!(keymap_test, [Ping, Pong]);

const PING: &str = "keymap_test::Ping";
const PONG: &str = "keymap_test::Pong";

const SECRET_DIR_TAG: &str = "yard-shortcut-secret-dir";
const SECRET_FILE_NAME: &str = "secret-keymap-file.json";
const SECRET_BROKEN_NAME: &str = "secret-broken-file.json";
const SECRET_OBJECT_NAME: &str = "secret-object-file.json";
const SECRET_NOTE: &str = "private-note-marker";
const SECRET_BROKEN_CONTENT: &str = "not-json-secret-content";
const SECRET_OBJECT_CONTENT: &str =
    r#"{"note": "not-array-secret-content", "bindings": {"ctrl-b": "keymap_test::Pong"}}"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "{SECRET_DIR_TAG}-{}-{}-{nanos:x}",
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
struct Group {
    id: u64,
    level: tracing::Level,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct Event {
    group: Option<u64>,
    level: tracing::Level,
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct Diagnostic {
    level: log::Level,
    target: String,
    group: Option<u64>,
    message: String,
}

struct Captured {
    /// Unfiltered text of every span, event, and log diagnostic across all
    /// targets, so nested calls (such as `yard_paths`) are checked for leaks.
    raw: Vec<String>,
    next_id: u64,
    spans: BTreeMap<u64, &'static str>,
    entered: Vec<u64>,
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            raw: Vec::new(),
            next_id: 1,
            spans: BTreeMap::new(),
            entered: Vec::new(),
            entered_groups: BTreeSet::new(),
            groups: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn current_keymap_group(&self) -> Option<u64> {
        self.entered
            .iter()
            .rev()
            .copied()
            .find(|id| self.spans[id].starts_with("yard_keymap"))
    }
}

struct Cursor {
    raw: usize,
    groups: usize,
    events: usize,
    diagnostics: usize,
}

impl Cursor {
    fn now() -> Self {
        let captured = CAPTURED.lock().unwrap();
        Self {
            raw: captured.raw.len(),
            groups: captured.groups.len(),
            events: captured.events.len(),
            diagnostics: captured.diagnostics.len(),
        }
    }
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let message = record.args().to_string();
        let target = record.target().to_owned();
        let mut captured = CAPTURED.lock().unwrap();
        let group = captured.current_keymap_group();
        captured
            .raw
            .push(format!("{} {target} {message}", record.level()));
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
            target,
            group,
            message,
        });
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let metadata = attributes.metadata();
        let target = metadata.target();
        let mut captured = CAPTURED.lock().unwrap();
        let id = captured.next_id;
        captured.next_id += 1;
        captured.raw.push(format!(
            "{} {target} span {} {:?}",
            metadata.level(),
            metadata.name(),
            fields.values
        ));
        if target.starts_with("yard_keymap") {
            captured.groups.push(Group {
                id,
                level: *metadata.level(),
                name: metadata.name(),
                fields: fields.values,
            });
        }
        captured.spans.insert(id, target);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap();
        let target = captured.spans.get(&id.into_u64()).copied().unwrap_or("");
        captured
            .raw
            .push(format!("record {target} {:?}", fields.values));
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        let target = metadata.target();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap();
        captured.raw.push(format!(
            "{} {target} event {:?} {:?}",
            metadata.level(),
            fields.message,
            fields.values
        ));
        if !target.starts_with("yard_keymap") {
            return;
        }
        let group = captured.current_keymap_group();
        captured.events.push(Event {
            group,
            level: *metadata.level(),
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = CAPTURED.lock().unwrap();
        if captured.spans[&id].starts_with("yard_keymap") {
            captured.entered_groups.insert(id);
        }
        captured.entered.push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(CAPTURED.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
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

fn assert_no_leaks(raw: &[String], secrets: &[&str]) {
    for line in raw {
        for secret in secrets {
            assert!(
                !line.contains(secret),
                "captured output leaked {secret:?} in {line:?}"
            );
        }
    }
}

fn assert_change_group(group: &Group, entered: &BTreeSet<u64>, expected_kind: &str) {
    assert!(
        entered.contains(&group.id),
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "shortcut-change");
    assert_eq!(
        group.fields,
        BTreeMap::from([("kind", expected_kind.to_owned())]),
        "unexpected shortcut-change fields: {:#?}",
        group.fields
    );
}

fn check_written(
    cx: &mut TestAppContext,
    path: &Path,
    change: ShortcutChange,
    expected_kind: &str,
    secrets: &[&str],
) {
    let cursor = Cursor::now();
    let outcome = tracing::subscriber::with_default(Trace, || {
        cx.update(|cx| change_shortcut(cx, path, change))
    });
    assert_eq!(outcome, Ok(ChangeOutcome::Written));

    let captured = CAPTURED.lock().unwrap();
    let groups = &captured.groups[cursor.groups..];
    let change_groups: Vec<&Group> = groups
        .iter()
        .filter(|group| group.name == "shortcut-change")
        .collect();
    assert_eq!(
        change_groups.len(),
        1,
        "expected one shortcut-change group for {expected_kind}, got {groups:#?}"
    );
    let group = change_groups[0];
    assert_change_group(group, &captured.entered_groups, expected_kind);

    let events: Vec<&Event> = captured.events[cursor.events..]
        .iter()
        .filter(|event| event.level != tracing::Level::TRACE)
        .collect();
    assert!(
        events.iter().any(|event| {
            event.group == Some(group.id)
                && event.level == tracing::Level::DEBUG
                && event.message.as_deref() == Some("written")
        }),
        "expected debug `written` event in {group:#?}, got {events:#?}"
    );

    let diagnostics = &captured.diagnostics[cursor.diagnostics..];
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.level <= log::Level::Warn),
        "unexpected warning or error for {expected_kind}: {diagnostics:#?}"
    );

    assert_no_leaks(&captured.raw[cursor.raw..], secrets);
}

fn check_refused(
    cx: &mut TestAppContext,
    path: &Path,
    change: ShortcutChange,
    expected_kind: &str,
    secrets: &[&str],
) {
    let cursor = Cursor::now();
    let outcome = tracing::subscriber::with_default(Trace, || {
        cx.update(|cx| change_shortcut(cx, path, change))
    });
    assert!(
        matches!(outcome, Err(ShortcutError::Unreadable(_))),
        "expected Unreadable for {expected_kind}, got {outcome:?}"
    );

    let captured = CAPTURED.lock().unwrap();
    let groups = &captured.groups[cursor.groups..];
    let change_groups: Vec<&Group> = groups
        .iter()
        .filter(|group| group.name == "shortcut-change")
        .collect();
    assert_eq!(
        change_groups.len(),
        1,
        "expected one shortcut-change group for {expected_kind}, got {groups:#?}"
    );
    let group = change_groups[0];
    assert_change_group(group, &captured.entered_groups, expected_kind);

    let events: Vec<&Event> = captured.events[cursor.events..]
        .iter()
        .filter(|event| event.level != tracing::Level::TRACE)
        .collect();
    let refused = events.iter().find(|event| {
        event.group == Some(group.id)
            && event.level == tracing::Level::DEBUG
            && event.message.as_deref() == Some("refused")
    });
    let Some(refused) = refused else {
        panic!("expected debug `refused` event in {group:#?}, got {events:#?}");
    };
    assert!(
        refused
            .fields
            .get("reason")
            .is_some_and(|reason| !reason.trim().is_empty()),
        "expected non-empty `reason` field on `refused` event: {refused:#?}"
    );

    assert!(
        captured.diagnostics[cursor.diagnostics..]
            .iter()
            .filter(|diagnostic| diagnostic.target.starts_with("yard_keymap"))
            .all(|diagnostic| {
                diagnostic.group == Some(group.id) && !diagnostic.message.trim().is_empty()
            }),
        "unexpected diagnostic in {:#?}",
        &captured.diagnostics[cursor.diagnostics..]
    );

    assert_no_leaks(&captured.raw[cursor.raw..], secrets);
}

// Alone in this binary: installs the process-wide diagnostic logger and
// captures every span, event, and log line emitted by `change_shortcut`.
#[gpui::test]
fn change_shortcut_logs_every_contract_line_without_paths_or_content(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let temp_str = temp.path().to_str().unwrap().to_owned();
    let path = temp.path().join(SECRET_FILE_NAME);
    let path_str = path.to_str().unwrap().to_owned();
    fs::write(
        &path,
        format!(r#"[{{"context": "Shell", "note": "{SECRET_NOTE}", "bindings": {{"ctrl-b": "{PONG}"}}}}]"#),
    )
    .unwrap();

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

    let base_secrets = [
        temp_str.as_str(),
        SECRET_DIR_TAG,
        path_str.as_str(),
        SECRET_FILE_NAME,
        SECRET_NOTE,
    ];

    // 1. Set on a default: `shortcut-change{kind="set"}` with debug `written`.
    let ping_default = bound(cx, PING, "ctrl-a", Some("Shell"));
    check_written(
        cx,
        &path,
        ShortcutChange::Set {
            action: PING.to_owned(),
            context: Some("Shell".to_owned()),
            keys: "ctrl-y".to_owned(),
            replacing: Some(ping_default),
        },
        "set",
        &base_secrets,
    );

    // 2. Remove a user binding: `shortcut-change{kind="remove"}` with debug `written`.
    cx.update(|cx| {
        load_user_keymap(cx, &path);
    });
    let pong_user = bound(cx, PONG, "ctrl-b", Some("Shell"));
    check_written(
        cx,
        &path,
        ShortcutChange::Remove {
            action: PONG.to_owned(),
            binding: pong_user,
        },
        "remove",
        &base_secrets,
    );

    // 3. Restore an action: `shortcut-change{kind="restore"}` with debug `written`.
    check_written(
        cx,
        &path,
        ShortcutChange::Restore {
            action: PING.to_owned(),
        },
        "restore",
        &base_secrets,
    );

    // 4. Broken files (not JSON, and not an array): `shortcut-change{kind}`
    // with debug `refused` and a non-empty `reason`, with no path, file name,
    // or file content leaked.
    let broken = temp.path().join(SECRET_BROKEN_NAME);
    let broken_str = broken.to_str().unwrap().to_owned();
    fs::write(&broken, SECRET_BROKEN_CONTENT).unwrap();
    let broken_secrets = [
        temp_str.as_str(),
        SECRET_DIR_TAG,
        broken_str.as_str(),
        SECRET_BROKEN_NAME,
        SECRET_BROKEN_CONTENT,
    ];
    check_refused(
        cx,
        &broken,
        ShortcutChange::Set {
            action: PING.to_owned(),
            context: Some("Shell".to_owned()),
            keys: "ctrl-z".to_owned(),
            replacing: None,
        },
        "set",
        &broken_secrets,
    );

    let object = temp.path().join(SECRET_OBJECT_NAME);
    let object_str = object.to_str().unwrap().to_owned();
    fs::write(&object, SECRET_OBJECT_CONTENT).unwrap();
    let object_secrets = [
        temp_str.as_str(),
        SECRET_DIR_TAG,
        object_str.as_str(),
        SECRET_OBJECT_NAME,
        "not-array-secret-content",
        SECRET_OBJECT_CONTENT,
    ];
    check_refused(
        cx,
        &object,
        ShortcutChange::Restore {
            action: PING.to_owned(),
        },
        "restore",
        &object_secrets,
    );

    // 5. Symbolic link: neither link nor target path/name leaks.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        const SECRET_LINK_NAME: &str = "secret-link-file.json";
        const SECRET_TARGET_NAME: &str = "private-target-keys.json";

        let target = temp.path().join(SECRET_TARGET_NAME);
        let target_str = target.to_str().unwrap().to_owned();
        fs::write(&target, format!(r#"[{{"note": "{SECRET_NOTE}"}}]"#)).unwrap();
        let link = temp.path().join(SECRET_LINK_NAME);
        let link_str = link.to_str().unwrap().to_owned();
        symlink(SECRET_TARGET_NAME, &link).unwrap();
        let link_secrets = [
            temp_str.as_str(),
            SECRET_DIR_TAG,
            link_str.as_str(),
            SECRET_LINK_NAME,
            target_str.as_str(),
            SECRET_TARGET_NAME,
            SECRET_NOTE,
        ];
        check_written(
            cx,
            &link,
            ShortcutChange::Set {
                action: PONG.to_owned(),
                context: Some("Shell".to_owned()),
                keys: "ctrl-k".to_owned(),
                replacing: None,
            },
            "set",
            &link_secrets,
        );
    }

    // 6. Listing logs nothing, even when a default binding cannot be built on
    // the current layout (no `binding refused` event, no span, no log).
    cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-",
                Box::new(Ping),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
    });
    let cursor = Cursor::now();
    let listed = tracing::subscriber::with_default(Trace, || cx.read(shortcuts));
    let ping = listed
        .iter()
        .find(|shortcut| shortcut.action == PING)
        .expect("Ping must still be listed");
    assert!(
        ping.bindings.iter().all(|binding| binding.keys != "ctrl-"),
        "unbuildable default should not be listed as active: {ping:#?}"
    );
    {
        let captured = CAPTURED.lock().unwrap();
        assert!(
            captured.raw[cursor.raw..].is_empty(),
            "shortcuts(cx) must log nothing, got {:#?}",
            &captured.raw[cursor.raw..]
        );
        assert!(
            captured.groups[cursor.groups..].is_empty(),
            "shortcuts(cx) opened groups: {:#?}",
            &captured.groups[cursor.groups..]
        );
        assert!(
            captured.events[cursor.events..].is_empty(),
            "shortcuts(cx) emitted events: {:#?}",
            &captured.events[cursor.events..]
        );
        assert!(
            captured.diagnostics[cursor.diagnostics..].is_empty(),
            "shortcuts(cx) emitted diagnostics: {:#?}",
            &captured.diagnostics[cursor.diagnostics..]
        );
    }

    let captured = CAPTURED.lock().unwrap();
    assert!(
        captured.entered.is_empty(),
        "unclosed spans: {:?}",
        captured.entered
    );
    assert!(
        !captured
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.level == log::Level::Error
                && diagnostic.target.starts_with("yard_keymap")),
        "unexpected error in {:#?}",
        captured.diagnostics
    );
}
