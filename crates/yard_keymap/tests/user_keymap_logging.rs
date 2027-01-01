use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::load_user_keymap;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

gpui::actions!(keymap_test, [Ping, Pong]);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-logging-{}-{}-{nanos:x}",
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

fn assert_load_group(group: &TraceGroup, expected_path: &Path) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "keymap-load");
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected keymap-load fields: {:#?}",
        group.fields
    );
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected keymap-load path {display} (or {debug}), got {actual}"
    );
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

fn assert_warn(diagnostic: &DiagnosticRecord, expected_group: u64, expected_prefix: &str) {
    assert_eq!(diagnostic.level, log::Level::Warn);
    assert_eq!(diagnostic.group, Some(expected_group));
    let Some(reason) = diagnostic.message.strip_prefix(expected_prefix) else {
        panic!("unexpected diagnostic message: {}", diagnostic.message);
    };
    assert!(
        !reason.trim().is_empty(),
        "no reason after {expected_prefix:?} in {:?}",
        diagnostic.message
    );
}

fn expect_len<'a, T: std::fmt::Debug>(items: &'a [T], expected: usize, what: &str) -> &'a [T] {
    assert_eq!(
        items.len(),
        expected,
        "expected {expected} {what}, got {items:#?}"
    );
    items
}

#[gpui::test]
fn load_user_keymap_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    // No file: `keymap-load{path}` opens, `no keymap file` inside, and nothing more.
    yard_log_capture::capture_logs(|trace| {
        let missing = temp.path().join("missing/keymap.json");
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &missing)), 0);
        let groups = keymap_groups(trace);
        let groups = expect_len(&groups, 1, "groups");
        let group = groups[0].id;
        assert_load_group(&groups[0], &missing);
        let events = keymap_events(trace);
        let events = expect_len(&events, 1, "events");
        assert_debug_event(&events[0], group, "no keymap file", &[]);
        assert_eq!(
            trace
                .lines()
                .into_iter()
                .filter(|e| e.target.starts_with("yard_keymap"))
                .count(),
            1
        );
        expect_len(&keymap_diagnostics(trace), 0, "diagnostics");
        trace.assert_no_errors();
    });

    // A file: a `bound` line per bound binding, a WARN naming each unreadable entry,
    // and `user keys bound` with count and skipped at the end.
    yard_log_capture::capture_logs(|trace| {
        let path = temp.path().join("keymap.json");
        fs::write(
            &path,
            r#"[
                {"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping", "shift-escape": null}},
                {"bindings": {"cmd-alt-q": ["zed::Unbind", "keymap_test::Ping"]}},
                "not an object",
                {"context": "Shell &&", "bindings": {"ctrl-z": "keymap_test::Pong"}},
                {"bindings": {"cmd-+-x": "keymap_test::Ping", "ctrl-n": "keymap_test::Nope", "ctrl-a": "keymap_test::Pong"}}
            ]"#,
        )
        .unwrap();
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 4);
        let (pings_bound, pongs_bound) = cx.update(|cx| {
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            (
                keymap.bindings_for_action(&Ping).count(),
                keymap.bindings_for_action(&Pong).count(),
            )
        });
        assert_eq!((pings_bound, pongs_bound), (1, 1));

        let groups = keymap_groups(trace);
        let groups = expect_len(&groups, 1, "groups");
        let group = groups[0].id;
        assert_load_group(&groups[0], &path);

        let events = keymap_events(trace);
        let events = expect_len(&events, 5, "events");
        let bound_lines = &events[..4];
        let summary = &events[4];
        for (keys, action, context) in [
            ("cmd-shift-z", "keymap_test::Ping", "Shell"),
            ("shift-escape", "zed::NoAction", "Shell"),
            ("cmd-alt-q", "zed::Unbind", ""),
            ("ctrl-a", "keymap_test::Pong", ""),
        ] {
            let matching = bound_lines
                .iter()
                .filter(|event| {
                    event.group == Some(group)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "bound"
                        && event.fields
                            == BTreeMap::from([
                                ("keys".to_owned(), keys.to_owned()),
                                ("action".to_owned(), action.to_owned()),
                                ("context".to_owned(), context.to_owned()),
                            ])
                })
                .count();
            assert_eq!(
                matching, 1,
                "one `bound` line with keys={keys} action={action} context={context:?} in {bound_lines:#?}"
            );
        }
        assert_debug_event(
            summary,
            group,
            "user keys bound",
            &[("count", "4"), ("skipped", "4")],
        );

        let diagnostics = keymap_diagnostics(trace);
        let diagnostics = expect_len(&diagnostics, 4, "diagnostics");
        let whats = ["section 2", "section 3", "cmd-+-x", "ctrl-n"];
        for (diagnostic, what) in diagnostics.iter().zip(whats) {
            assert_warn(diagnostic, group, &format!("keymap.json: {what}: "));
        }
        for diagnostic in diagnostics {
            assert!(
                diagnostic.order < summary.order,
                "a WARN was logged after `user keys bound`"
            );
        }
        trace.assert_no_errors();
    });

    // A file that is not valid JSON and one that is not an array: one WARN each, nothing bound.
    for (file, content) in [
        ("broken.json", "not json"),
        (
            "object.json",
            r#"{"bindings": {"ctrl-a": "keymap_test::Ping"}}"#,
        ),
    ] {
        yard_log_capture::capture_logs(|trace| {
            let bad = temp.path().join(file);
            fs::write(&bad, content).unwrap();
            assert_eq!(cx.update(|cx| load_user_keymap(cx, &bad)), 0);
            let groups = keymap_groups(trace);
            let groups = expect_len(&groups, 1, "groups");
            let group = groups[0].id;
            assert_load_group(&groups[0], &bad);
            let events = keymap_events(trace);
            for event in &events {
                assert_eq!(event.group, Some(group));
                assert_eq!(event.level, tracing::Level::DEBUG);
                assert_eq!(event.message, "user keys bound");
                assert_eq!(
                    event.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                    ["count", "skipped"],
                    "unexpected fields in {event:#?}"
                );
                assert_eq!(event.fields["count"], "0");
            }
            assert!(events.len() <= 1, "unexpected events in {events:#?}");
            let diagnostics = keymap_diagnostics(trace);
            let diagnostics = expect_len(&diagnostics, 1, "diagnostics");
            assert_warn(&diagnostics[0], group, "keymap.json:");
            trace.assert_no_errors();
        });
    }

    // A right file using `context`, `use_key_equivalents`, `unbind`, and `bindings`.
    yard_log_capture::capture_logs(|trace| {
        let right = temp.path().join("right.json");
        fs::write(
            &right,
            r#"[{
                "context": "Shell",
                "use_key_equivalents": true,
                "unbind": {"ctrl-a": "keymap_test::Ping"},
                "bindings": {"ctrl-b": "keymap_test::Pong"}
            }]"#,
        )
        .unwrap();
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &right)), 2);
        let groups = keymap_groups(trace);
        let groups = expect_len(&groups, 1, "groups");
        let group = groups[0].id;
        assert_load_group(&groups[0], &right);
        let events = keymap_events(trace);
        let events = expect_len(&events, 3, "events");
        let bound_lines = &events[..2];
        for (keys, action) in [("ctrl-a", "zed::Unbind"), ("ctrl-b", "keymap_test::Pong")] {
            let matching = bound_lines
                .iter()
                .filter(|event| {
                    event.group == Some(group)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "bound"
                        && event.fields
                            == BTreeMap::from([
                                ("keys".to_owned(), keys.to_owned()),
                                ("action".to_owned(), action.to_owned()),
                                ("context".to_owned(), "Shell".to_owned()),
                            ])
                })
                .count();
            assert_eq!(
                matching, 1,
                "one `bound` line with keys={keys} action={action} context=\"Shell\" in {bound_lines:#?}"
            );
        }
        assert_debug_event(
            &events[2],
            group,
            "user keys bound",
            &[("count", "2"), ("skipped", "0")],
        );
        expect_len(&keymap_diagnostics(trace), 0, "diagnostics");
        trace.assert_no_errors();
    });

    // An unknown key in a section: one WARN naming the section and key, bindings still load.
    yard_log_capture::capture_logs(|trace| {
        let unknown_key = temp.path().join("unknown_key.json");
        fs::write(
            &unknown_key,
            r#"[{
                "context": "Shell",
                "unknown_field": true,
                "bindings": {"ctrl-b": "keymap_test::Pong"}
            }]"#,
        )
        .unwrap();
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &unknown_key)), 1);
        let groups = keymap_groups(trace);
        let groups = expect_len(&groups, 1, "groups");
        let group = groups[0].id;
        assert_load_group(&groups[0], &unknown_key);
        let events = keymap_events(trace);
        let events = expect_len(&events, 2, "events");
        assert_debug_event(
            &events[0],
            group,
            "bound",
            &[
                ("keys", "ctrl-b"),
                ("action", "keymap_test::Pong"),
                ("context", "Shell"),
            ],
        );
        let summary = &events[1];
        assert_eq!(summary.group, Some(group));
        assert_eq!(summary.level, tracing::Level::DEBUG);
        assert_eq!(summary.message, "user keys bound");
        assert_eq!(
            summary
                .fields
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["count", "skipped"]
        );
        assert_eq!(summary.fields["count"], "1");
        let diagnostics = keymap_diagnostics(trace);
        let diagnostics = expect_len(&diagnostics, 1, "diagnostics");
        assert_warn(&diagnostics[0], group, "keymap.json: section 0: ");
        assert!(
            diagnostics[0].message.contains("unknown_field"),
            "expected unknown key name in {:?}",
            diagnostics[0].message
        );
        assert!(
            diagnostics[0].order < summary.order,
            "a WARN was logged after `user keys bound`"
        );
        trace.assert_no_errors();
    });

    // Bad `unbind` values: one WARN per bad entry, valid entry still loads.
    yard_log_capture::capture_logs(|trace| {
        let bad_unbind = temp.path().join("bad_unbind.json");
        fs::write(
            &bad_unbind,
            r#"[{
                "context": "Shell",
                "unbind": {
                    "ctrl-a": null,
                    "ctrl-b": ["zed::Unbind", "keymap_test::Ping"],
                    "ctrl-c": "zed::Unbind",
                    "ctrl-d": "keymap_test::Ping"
                }
            }]"#,
        )
        .unwrap();
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &bad_unbind)), 1);
        let groups = keymap_groups(trace);
        let groups = expect_len(&groups, 1, "groups");
        let group = groups[0].id;
        assert_load_group(&groups[0], &bad_unbind);
        let events = keymap_events(trace);
        let events = expect_len(&events, 2, "events");
        assert_debug_event(
            &events[0],
            group,
            "bound",
            &[
                ("keys", "ctrl-d"),
                ("action", "zed::Unbind"),
                ("context", "Shell"),
            ],
        );
        let summary = &events[1];
        assert_debug_event(
            summary,
            group,
            "user keys bound",
            &[("count", "1"), ("skipped", "3")],
        );
        let diagnostics = keymap_diagnostics(trace);
        let diagnostics = expect_len(&diagnostics, 3, "diagnostics");
        for (diagnostic, key) in diagnostics.iter().zip(["ctrl-a", "ctrl-b", "ctrl-c"]) {
            assert_warn(diagnostic, group, &format!("keymap.json: {key}: "));
            assert!(
                diagnostic.order < summary.order,
                "a WARN was logged after `user keys bound`"
            );
        }
        trace.assert_no_errors();
    });
}
