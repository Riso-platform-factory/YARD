use gpui::TestAppContext;
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, load_user_keymap, menus_installed, on_bindings_rebuilt,
    rebuild_bindings, register_bindings, watch_user_keymap,
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine, group_and_descendants};

yard_log_capture::install_before_main!();

/// A default binding of the shell, kept by the keymap so that a reload builds
/// it again.
fn default_key(keys: &str, action: impl gpui::Action, context: Option<&str>) -> BindingSpec {
    BindingSpec::new(keys, Box::new(action), context, BindingSource::Shell)
}

gpui::actions!(keymap_test, [Ping, Pong]);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-reload-logging-{}-{}-{nanos:x}",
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

fn keymap_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_keymap"))
        .collect()
}

fn keymap_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_keymap") && e.level != tracing::Level::TRACE)
        .collect()
}

fn keymap_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_keymap"))
        .collect()
}

fn is_inside(groups: &[TraceGroup], group: Option<u64>, ancestor: u64) -> bool {
    group.is_some_and(|id| group_and_descendants(groups, ancestor).contains(&id))
}

fn assert_path(group: &TraceGroup, expected_path: &Path) {
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected {} fields: {:#?}",
        group.name,
        group.fields
    );
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected {} path {display} (or {debug}), got {actual}",
        group.name
    );
}

fn assert_watch_group(group: &TraceGroup, expected_path: &Path) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "keymap-watch");
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
    assert_eq!(
        group.parent, None,
        "keymap-watch must not belong to another keymap group"
    );
    assert_path(group, expected_path);
}

fn assert_reload_group(group: &TraceGroup, expected_path: &Path, watch: u64) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "keymap-reload");
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
    assert_eq!(
        group.parent,
        Some(watch),
        "keymap-reload must be opened inside keymap-watch"
    );
    assert_path(group, expected_path);
}

fn reload_since(groups: &[TraceGroup], cursor: usize, expected_path: &Path, watch: u64) -> u64 {
    let groups_slice = &groups[cursor..];
    assert!(
        !groups_slice.is_empty(),
        "expected `keymap-reload` inside `keymap-watch`, got nothing"
    );
    let reload = &groups_slice[0];
    assert_reload_group(reload, expected_path, watch);
    for extra in &groups_slice[1..] {
        assert!(
            is_inside(groups, extra.parent, reload.id),
            "a group opened outside `keymap-reload`: {extra:#?}"
        );
        assert_ne!(
            extra.name, "keymap-reload",
            "a second `keymap-reload` group: {extra:#?}"
        );
    }
    reload.id
}

fn assert_debug_event(
    event: &TraceLine,
    expected_group: u64,
    expected_message: &str,
    expected_fields: &[(&str, &str)],
) {
    assert_eq!(event.group, Some(expected_group));
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, expected_message);
    let expected: BTreeMap<String, String> = expected_fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    assert_eq!(event.fields, expected);
}

fn assert_debug_event_inside(
    groups: &[TraceGroup],
    event: &TraceLine,
    ancestor: u64,
    expected_message: &str,
    expected_fields: &[(&str, &str)],
) {
    assert!(
        is_inside(groups, event.group, ancestor),
        "event outside `keymap-reload`: {event:#?}"
    );
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, expected_message);
    let expected: BTreeMap<String, String> = expected_fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    assert_eq!(event.fields, expected);
}

fn assert_warn_inside(
    groups: &[TraceGroup],
    diagnostic: &DiagnosticRecord,
    ancestor: u64,
    expected_prefix: &str,
) {
    assert_eq!(diagnostic.level, log::Level::Warn);
    assert!(
        is_inside(groups, diagnostic.group, ancestor),
        "WARN outside `keymap-reload`: {diagnostic:#?}"
    );
    let Some(reason) = diagnostic.message.strip_prefix(expected_prefix) else {
        panic!("unexpected diagnostic message: {}", diagnostic.message);
    };
    assert!(
        !reason.trim().is_empty(),
        "no reason after {expected_prefix:?} in {:?}",
        diagnostic.message
    );
}

fn events_since(events: &[TraceLine], cursor: usize, expected: usize) -> &[TraceLine] {
    let slice = &events[cursor..];
    assert_eq!(
        slice.len(),
        expected,
        "expected {expected} events, got {slice:#?}"
    );
    slice
}

fn diagnostics_since(
    diagnostics: &[DiagnosticRecord],
    cursor: usize,
    expected: usize,
) -> &[DiagnosticRecord] {
    let slice = &diagnostics[cursor..];
    assert_eq!(
        slice.len(),
        expected,
        "expected {expected} diagnostics, got {slice:#?}"
    );
    slice
}

fn assert_nothing_new(
    groups: &[TraceGroup],
    events: &[TraceLine],
    diagnostics: &[DiagnosticRecord],
    cursors: (usize, usize, usize),
) {
    assert_eq!(groups[cursors.0..].len(), 0, "{:#?}", &groups[cursors.0..]);
    events_since(events, cursors.1, 0);
    diagnostics_since(diagnostics, cursors.2, 0);
}

#[gpui::test]
fn watching_and_reloading_log_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let path = temp.path().join("keymap.json");
        fs::write(
            &path,
            r#"[{"context": "Shell", "bindings": {"ctrl-p": "keymap_test::Pong"}}]"#,
        )
        .unwrap();
        cx.update(|cx| {
            register_bindings(
                cx,
                vec![
                    default_key("ctrl-a", Ping, Some("Shell")),
                    default_key("ctrl-b", Pong, Some("Shell")),
                ],
            );
            load_user_keymap(cx, &path);
            watch_user_keymap(cx, path.clone());
        });

        // The watching starts: `keymap-watch{path}` opens and logs `started` at DEBUG.
        let groups = keymap_groups(trace);
        let events = keymap_events(trace);
        let diagnostics = keymap_diagnostics(trace);
        let [load, watch] = &groups[..] else {
            panic!("expected 2 groups, got {groups:#?}");
        };
        assert_eq!(load.name, "keymap-load");
        assert_watch_group(watch, &path);
        let step_events = events_since(&events, 0, 3);
        assert_debug_event(&step_events[2], watch.id, "started", &[]);
        assert!(
            diagnostics.is_empty(),
            "expected no diagnostics, got {diagnostics:#?}"
        );
        let watch_id = watch.id;
        let mut groups_cursor = groups.len();
        let mut events_cursor = events.len();
        let mut diagnostics_cursor = diagnostics.len();

        // A check that finds nothing new opens no group and logs nothing.
        for _ in 0..2 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
        assert_nothing_new(
            &keymap_groups(trace),
            &keymap_events(trace),
            &keymap_diagnostics(trace),
            (groups_cursor, events_cursor, diagnostics_cursor),
        );

        // A reload with changed bytes and identical bindings still reports changed=false.
        let same_keymap = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{same_keymap}\n")).unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = keymap_groups(trace);
            let events = keymap_events(trace);
            let diagnostics = keymap_diagnostics(trace);
            let reload = reload_since(&groups, groups_cursor, &path, watch_id);
            let step_events = events_since(&events, events_cursor, 4);
            assert_debug_event(
                &step_events[3],
                reload,
                "bindings rebuilt",
                &[("count", "3"), ("foreign", "0"), ("changed", "false")],
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // The file changed: inside `keymap-watch`, `keymap-reload{path}` logs
        // `defaults bound`, `bound`, WARN, `user keys bound`, and `bindings rebuilt`.
        fs::write(
            &path,
            r#"[
                {"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping"}},
                "not an object"
            ]"#,
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = keymap_groups(trace);
            let events = keymap_events(trace);
            let diagnostics = keymap_diagnostics(trace);
            let reload = reload_since(&groups, groups_cursor, &path, watch_id);
            let step_events = events_since(&events, events_cursor, 4);
            assert_debug_event(&step_events[0], reload, "defaults bound", &[("count", "2")]);
            assert_debug_event_inside(
                &groups,
                &step_events[1],
                reload,
                "bound",
                &[
                    ("keys", "cmd-shift-z"),
                    ("action", "keymap_test::Ping"),
                    ("context", "Shell"),
                ],
            );
            assert_debug_event_inside(
                &groups,
                &step_events[2],
                reload,
                "user keys bound",
                &[("count", "1"), ("skipped", "1")],
            );
            assert_debug_event(
                &step_events[3],
                reload,
                "bindings rebuilt",
                &[("count", "3"), ("foreign", "0"), ("changed", "true")],
            );
            let step_diagnostics = diagnostics_since(&diagnostics, diagnostics_cursor, 1);
            assert_warn_inside(
                &groups,
                &step_diagnostics[0],
                reload,
                "keymap.json: section 1: ",
            );
            assert!(
                step_diagnostics[0].order < step_events[2].order,
                "a WARN was logged after `user keys bound`"
            );
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // The same file again is nothing new.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_nothing_new(
            &keymap_groups(trace),
            &keymap_events(trace),
            &keymap_diagnostics(trace),
            (groups_cursor, events_cursor, diagnostics_cursor),
        );

        // The file deleted: `defaults bound`, `no keymap file`, then the rebuild summary.
        fs::remove_file(&path).unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = keymap_groups(trace);
            let events = keymap_events(trace);
            let diagnostics = keymap_diagnostics(trace);
            let reload = reload_since(&groups, groups_cursor, &path, watch_id);
            let step_events = events_since(&events, events_cursor, 3);
            assert_debug_event(&step_events[0], reload, "defaults bound", &[("count", "2")]);
            assert_debug_event_inside(&groups, &step_events[1], reload, "no keymap file", &[]);
            assert_debug_event(
                &step_events[2],
                reload,
                "bindings rebuilt",
                &[("count", "2"), ("foreign", "0"), ("changed", "true")],
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // While the file stays deleted, a check finds nothing new.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_nothing_new(
            &keymap_groups(trace),
            &keymap_events(trace),
            &keymap_diagnostics(trace),
            (groups_cursor, events_cursor, diagnostics_cursor),
        );

        // The file created again binds its keys.
        fs::write(
            &path,
            r#"[{"context": "Shell", "bindings": {"cmd-alt-q": "keymap_test::Pong"}}]"#,
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = keymap_groups(trace);
            let events = keymap_events(trace);
            let diagnostics = keymap_diagnostics(trace);
            let reload = reload_since(&groups, groups_cursor, &path, watch_id);
            let step_events = events_since(&events, events_cursor, 4);
            assert_debug_event(&step_events[0], reload, "defaults bound", &[("count", "2")]);
            assert_debug_event_inside(
                &groups,
                &step_events[1],
                reload,
                "bound",
                &[
                    ("keys", "cmd-alt-q"),
                    ("action", "keymap_test::Pong"),
                    ("context", "Shell"),
                ],
            );
            assert_debug_event_inside(
                &groups,
                &step_events[2],
                reload,
                "user keys bound",
                &[("count", "1"), ("skipped", "0")],
            );
            assert_debug_event(
                &step_events[3],
                reload,
                "bindings rebuilt",
                &[("count", "3"), ("foreign", "0"), ("changed", "true")],
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // A file that is not valid JSON: logs WARN and `kept the last shortcuts`.
        fs::write(&path, "not json").unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = keymap_groups(trace);
            let events = keymap_events(trace);
            let diagnostics = keymap_diagnostics(trace);
            let reload = reload_since(&groups, groups_cursor, &path, watch_id);
            let step_events = events_since(&events, events_cursor, 1);
            assert_debug_event(&step_events[0], reload, "kept the last shortcuts", &[]);
            let step_diagnostics = diagnostics_since(&diagnostics, diagnostics_cursor, 1);
            assert_warn_inside(&groups, &step_diagnostics[0], reload, "keymap.json:");
            assert!(
                !step_diagnostics[0]
                    .message
                    .contains(&path.display().to_string()),
                "WARN must not include the full path: {:?}",
                step_diagnostics[0].message
            );
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // The same broken content is not reported again.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_nothing_new(
            &keymap_groups(trace),
            &keymap_events(trace),
            &keymap_diagnostics(trace),
            (groups_cursor, events_cursor, diagnostics_cursor),
        );

        let diagnostics = keymap_diagnostics(trace);
        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.level == log::Level::Error),
            "unexpected error in {diagnostics:#?}"
        );
    });
}

#[gpui::test]
fn rebuild_calls_hook_and_counts_copy_in_foreign_bindings(cx: &mut TestAppContext) {
    let calls = Rc::new(Cell::new(0usize));
    let hook_calls = calls.clone();

    cx.update(|cx| {
        on_bindings_rebuilt(cx, move |cx| {
            hook_calls.set(hook_calls.get() + 1);
            menus_installed(cx);
        });
        register_bindings(cx, vec![default_key("ctrl-a", Ping, Some("Shell"))]);
        assert_eq!(calls.get(), 1);

        // Two direct bindings: an exact copy of the shell default and a distinct one.
        cx.bind_keys([
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
        ]);
    });

    yard_log_capture::capture_logs(|trace| {
        cx.update(rebuild_bindings);
        assert_eq!(calls.get(), 2);

        let events = keymap_events(trace);
        let first = events_since(&events, 0, 1);
        assert_eq!(first[0].group, None);
        assert_eq!(first[0].level, tracing::Level::DEBUG);
        assert_eq!(first[0].message, "bindings rebuilt");
        let expected_first: BTreeMap<String, String> = [
            ("count".to_owned(), "3".to_owned()),
            ("foreign".to_owned(), "2".to_owned()),
            ("changed".to_owned(), "true".to_owned()),
        ]
        .into_iter()
        .collect();
        assert_eq!(first[0].fields, expected_first);

        cx.update(rebuild_bindings);
        assert_eq!(calls.get(), 2);

        let events = keymap_events(trace);
        let second = events_since(&events, 1, 1);
        assert_eq!(second[0].group, None);
        assert_eq!(second[0].level, tracing::Level::DEBUG);
        assert_eq!(second[0].message, "bindings rebuilt");
        let expected_second: BTreeMap<String, String> = [
            ("count".to_owned(), "3".to_owned()),
            ("foreign".to_owned(), "2".to_owned()),
            ("changed".to_owned(), "false".to_owned()),
        ]
        .into_iter()
        .collect();
        assert_eq!(second[0].fields, expected_second);
    });
}
