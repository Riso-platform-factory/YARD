//! Logging of `change_shortcut`: the `shortcut-change` group at `info` with
//! `kind`, the `debug` `written` / `refused` lines, and no path, file name, or
//! file content anywhere in the captured output.

use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, ChangeOutcome, ShortcutBinding, ShortcutChange, ShortcutError,
    change_shortcut, load_user_keymap, register_bindings, shortcuts,
};
use yard_log_capture::{TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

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

fn assert_change_group(group: &TraceGroup, expected_kind: &str) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "shortcut-change");
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
    assert_eq!(
        group.fields,
        BTreeMap::from([("kind".to_owned(), expected_kind.to_owned())]),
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
    yard_log_capture::capture_logs(|trace| {
        let outcome = cx.update(|cx| change_shortcut(cx, path, change));
        assert_eq!(outcome, Ok(ChangeOutcome::Written));

        let groups: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_keymap"))
            .collect();
        let change_groups: Vec<&TraceGroup> = groups
            .iter()
            .filter(|group| group.name == "shortcut-change")
            .collect();
        assert_eq!(
            change_groups.len(),
            1,
            "expected one shortcut-change group for {expected_kind}, got {groups:#?}"
        );
        let group = change_groups[0];
        assert_change_group(group, expected_kind);

        let events: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|event| {
                event.target.starts_with("yard_keymap") && event.level != tracing::Level::TRACE
            })
            .collect();
        assert!(
            events.iter().any(|event| {
                event.group == Some(group.id)
                    && event.level == tracing::Level::DEBUG
                    && event.message == "written"
            }),
            "expected debug `written` event in {group:#?}, got {events:#?}"
        );

        let diagnostics = trace.records();
        assert!(
            !diagnostics.iter().any(|diagnostic| {
                diagnostic.target.starts_with("yard_keymap") && diagnostic.level <= log::Level::Warn
            }),
            "unexpected warning or error for {expected_kind}: {diagnostics:#?}"
        );

        trace.assert_absent(secrets, expected_kind);
    });
}

fn check_refused(
    cx: &mut TestAppContext,
    path: &Path,
    change: ShortcutChange,
    expected_kind: &str,
    secrets: &[&str],
) {
    yard_log_capture::capture_logs(|trace| {
        let outcome = cx.update(|cx| change_shortcut(cx, path, change));
        assert!(
            matches!(outcome, Err(ShortcutError::Unreadable(_))),
            "expected Unreadable for {expected_kind}, got {outcome:?}"
        );

        let groups: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_keymap"))
            .collect();
        let change_groups: Vec<&TraceGroup> = groups
            .iter()
            .filter(|group| group.name == "shortcut-change")
            .collect();
        assert_eq!(
            change_groups.len(),
            1,
            "expected one shortcut-change group for {expected_kind}, got {groups:#?}"
        );
        let group = change_groups[0];
        assert_change_group(group, expected_kind);

        let events: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|event| {
                event.target.starts_with("yard_keymap") && event.level != tracing::Level::TRACE
            })
            .collect();
        let refused = events.iter().find(|event| {
            event.group == Some(group.id)
                && event.level == tracing::Level::DEBUG
                && event.message == "refused"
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

        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|diagnostic| diagnostic.target.starts_with("yard_keymap"))
            .collect();
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.group == Some(group.id)
                    && !diagnostic.message.trim().is_empty()),
            "unexpected diagnostic in {diagnostics:#?}"
        );
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.level == log::Level::Error),
            "unexpected error in {diagnostics:#?}"
        );

        trace.assert_absent(secrets, expected_kind);
    });
}

#[gpui::test]
fn change_shortcut_logs_every_contract_line_without_paths_or_content(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let temp_str = temp.path().to_str().unwrap().to_owned();
    let path = temp.path().join(SECRET_FILE_NAME);
    let path_str = path.to_str().unwrap().to_owned();
    fs::write(
        &path,
        format!(
            r#"[{{"context": "Shell", "note": "{SECRET_NOTE}", "bindings": {{"ctrl-b": "{PONG}"}}}}]"#
        ),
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
    let listed = yard_log_capture::capture_logs(|trace| {
        let listed = cx.read(shortcuts);
        assert!(
            trace.groups().is_empty(),
            "shortcuts(cx) opened groups: {:#?}",
            trace.groups()
        );
        assert!(
            trace.lines().is_empty(),
            "shortcuts(cx) emitted events: {:#?}",
            trace.lines()
        );
        assert!(
            trace.records().is_empty(),
            "shortcuts(cx) emitted diagnostics: {:#?}",
            trace.records()
        );
        listed
    });
    let ping = listed
        .iter()
        .find(|shortcut| shortcut.action == PING)
        .expect("Ping must still be listed");
    assert!(
        ping.bindings.iter().all(|binding| binding.keys != "ctrl-"),
        "unbuildable default should not be listed as active: {ping:#?}"
    );
}
