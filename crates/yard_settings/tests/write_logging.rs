use gpui::{Task, TestAppContext};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_settings::{Settings, get, init, load, register, write};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-write-logging-{}-{}-{nanos:x}",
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

fn settle<T: 'static>(cx: &mut TestAppContext, task: Task<T>) -> T {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
#[serde(default)]
struct First {
    greeting: String,
    size: u32,
    enabled: bool,
}

impl Default for First {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
            enabled: true,
        }
    }
}

impl Settings for First {
    const KEY: &'static str = "first";
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
#[serde(default)]
struct Second {
    label: String,
    limit: usize,
}

impl Default for Second {
    fn default() -> Self {
        Self {
            label: "panel".into(),
            limit: 3,
        }
    }
}

impl Settings for Second {
    const KEY: &'static str = "second";
}

fn settings_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_settings"))
        .collect()
}

fn file_write_parents(trace: &Trace) -> Vec<Option<u64>> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.name == "file-write")
        .map(|g| g.parent)
        .collect()
}

fn settings_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_settings"))
        .collect()
}

fn settings_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_settings"))
        .collect()
}

fn assert_write_group(group: &TraceGroup, expected_section: &str, expected_field: &str) {
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-write");
    assert_eq!(
        group.fields,
        BTreeMap::from([
            ("section".to_owned(), expected_section.to_owned()),
            ("field".to_owned(), expected_field.to_owned()),
        ]),
        "unexpected settings-write fields: {:#?}",
        group.fields
    );
}

fn assert_path_fields(fields: &BTreeMap<String, String>, expected_path: &Path) {
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected fields: {fields:#?}"
    );
    let actual = &fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected path {display} (or {debug}), got {actual}"
    );
}

fn assert_reload_group(group: &TraceGroup, expected_path: &Path, write_group: u64) {
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-reload");
    assert_eq!(
        group.parent,
        Some(write_group),
        "settings-reload of a write must belong to settings-write"
    );
    assert_path_fields(&group.fields, expected_path);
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

fn assert_written_event(event: &TraceLine, expected_group: u64, expected_path: &Path) {
    assert_eq!(event.group, Some(expected_group));
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, "written");
    assert_path_fields(&event.fields, expected_path);
}

fn groups_since(groups: &[TraceGroup], cursor: usize, expected: usize) -> &[TraceGroup] {
    let slice = &groups[cursor..];
    assert_eq!(
        slice.len(),
        expected,
        "expected {expected} groups, got {slice:#?}"
    );
    slice
}

fn events_since(events: &[TraceLine], cursor: usize, expected: usize) -> Vec<&TraceLine> {
    let matched: Vec<&TraceLine> = events[cursor..]
        .iter()
        .filter(|event| event.level != tracing::Level::TRACE)
        .collect();
    assert_eq!(
        matched.len(),
        expected,
        "expected {expected} events, got {matched:#?}"
    );
    matched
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

fn assert_diagnostic(
    diagnostic: &DiagnosticRecord,
    expected_group: u64,
    expected_level: log::Level,
    expected_message: &str,
) {
    assert_eq!(diagnostic.level, expected_level);
    assert_eq!(diagnostic.group, Some(expected_group));
    assert_eq!(diagnostic.message, expected_message);
}

fn assert_diagnostic_reason(
    diagnostic: &DiagnosticRecord,
    expected_group: u64,
    expected_level: log::Level,
    expected_prefix: &str,
) {
    assert_eq!(diagnostic.level, expected_level);
    assert_eq!(diagnostic.group, Some(expected_group));
    let Some(reason) = diagnostic.message.strip_prefix(expected_prefix) else {
        panic!("unexpected diagnostic message: {}", diagnostic.message);
    };
    assert!(!reason.trim().is_empty());
}

#[gpui::test]
fn write_operations_open_groups_and_log_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let path = temp.path().join("settings.json");
        fs::write(
            &path,
            r#"{"b": 1, "first": {"size": 3, "greeting": "hi"}, "a": 2}"#,
        )
        .unwrap();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<First>(cx);
        });
        cx.read(|cx| assert_eq!(get::<First>(cx).size, 3));

        let mut groups_cursor = settings_groups(trace).len();
        let mut events_cursor = settings_events(trace).len();
        let mut diagnostics_cursor = settings_diagnostics(trace).len();

        // A write opens `settings-write{section, field}` around `file-write`, `written{path}`,
        // and the `settings-reload` of the new content, with its `changed` lines.
        let file_writes_cursor = file_write_parents(trace).len();
        let task = cx.update(|cx| write::<First>(cx, "size", json!(4)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<First>(cx).size, 4));
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let all_file_writes = file_write_parents(trace);
            let groups = groups_since(&all_groups, groups_cursor, 2);
            assert_write_group(&groups[0], "first", "size");
            assert_eq!(
                &all_file_writes[file_writes_cursor..],
                &[Some(groups[0].id)],
                "file-write must stay nested inside settings-write across the async work"
            );
            assert_reload_group(&groups[1], &path, groups[0].id);
            let events = events_since(&all_events, events_cursor, 3);
            assert_written_event(events[0], groups[0].id, &path);
            assert_debug_event(events[1], groups[1].id, "changed", &[("section", "first")]);
            assert_debug_event(events[2], groups[1].id, "reloaded", &[("changed", "1")]);
            assert!(
                events[0].order < groups[1].order,
                "`written` must precede the settings-reload group"
            );
            diagnostics_since(&all_diagnostics, diagnostics_cursor, 0);
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // The same value logs `unchanged`: no `written`, no reload, no diagnostic.
        let task = cx.update(|cx| write::<First>(cx, "size", json!(4)));
        let _ = settle(cx, task);
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "size");
            let events = events_since(&all_events, events_cursor, 1);
            assert_debug_event(events[0], groups[0].id, "unchanged", &[]);
            diagnostics_since(&all_diagnostics, diagnostics_cursor, 0);
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // A file that cannot be read warns inside the write's group.
        fs::write(&path, r#"{"first": "#).unwrap();
        let task = cx.update(|cx| write::<First>(cx, "size", json!(9)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<First>(cx).size, 4));
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "size");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic_reason(
                &diagnostics[0],
                groups[0].id,
                log::Level::Warn,
                "the settings file is not written: ",
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // A section that is not a JSON object warns the same way.
        fs::write(&path, r#"{"first": 42, "b": 1}"#).unwrap();
        let task = cx.update(|cx| write::<First>(cx, "size", json!(9)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<First>(cx).size, 4));
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "size");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic_reason(
                &diagnostics[0],
                groups[0].id,
                log::Level::Warn,
                "the settings file is not written: ",
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // A value of the wrong type is the code's mistake: an ERROR.
        fs::write(&path, r#"{"first": {"size": 4, "greeting": "hi"}, "b": 1}"#).unwrap();
        let task = cx.update(|cx| write::<First>(cx, "size", json!("big")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<First>(cx).size, 4));
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "size");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic_reason(
                &diagnostics[0],
                groups[0].id,
                log::Level::Error,
                "section first cannot take size: ",
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // A field that is not one of the section's.
        let task = cx.update(|cx| write::<First>(cx, "nope", json!(1)));
        let _ = settle(cx, task);
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "nope");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic(
                &diagnostics[0],
                groups[0].id,
                log::Level::Error,
                "section first has no field nope",
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
            diagnostics_cursor = all_diagnostics.len();
        }

        // A section that is not registered.
        let task = cx.update(|cx| write::<Second>(cx, "label", json!("x")));
        let _ = settle(cx, task);
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "second", "label");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic(
                &diagnostics[0],
                groups[0].id,
                log::Level::Error,
                "section second is not registered",
            );
        }

        // A file that cannot be written.
        let sealed_dir = temp.path().join("sealed");
        fs::create_dir_all(&sealed_dir).unwrap();
        let sealed_path = sealed_dir.join("settings.json");
        fs::write(&sealed_path, r#"{"first": {"size": 7}}"#).unwrap();
        #[cfg(unix)]
        let original = fs::metadata(&sealed_dir).unwrap().permissions();
        #[cfg(unix)]
        {
            let mut read_only = original.clone();
            read_only.set_readonly(true);
            fs::set_permissions(&sealed_dir, read_only).unwrap();
        }

        let app = cx.new_app();
        app.update(|cx| {
            init(cx);
            load(cx, sealed_path.clone());
            register::<First>(cx);
        });
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0x1)
                .open(&sealed_path)
                .unwrap()
        };
        groups_cursor = settings_groups(trace).len();
        events_cursor = settings_events(trace).len();
        diagnostics_cursor = settings_diagnostics(trace).len();
        let task = app.update(|cx| write::<First>(cx, "size", json!(8)));
        {
            let slot = Rc::new(RefCell::new(None));
            let out = slot.clone();
            app.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            app.run_until_parked();
            let _ = slot.borrow_mut().take().expect("task did not complete");
        }
        app.read(|cx| assert_eq!(get::<First>(cx).size, 7));
        {
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let groups = groups_since(&all_groups, groups_cursor, 1);
            assert_write_group(&groups[0], "first", "size");
            events_since(&all_events, events_cursor, 0);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 1);
            assert_diagnostic_reason(
                &diagnostics[0],
                groups[0].id,
                log::Level::Error,
                "the settings file cannot be written: ",
            );
        }

        #[cfg(unix)]
        fs::set_permissions(&sealed_dir, original).unwrap();
        #[cfg(windows)]
        drop(held);
        assert_eq!(
            fs::read_to_string(&sealed_path).unwrap(),
            r#"{"first": {"size": 7}}"#
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let folder = "private-target-directory";
            let stem = "private-target-name";
            let target = temp.path().join(folder).join(format!("{stem}.json"));
            fs::create_dir(target.parent().unwrap()).unwrap();
            fs::rename(&path, &target).unwrap();
            symlink(&target, &path).unwrap();
            let raw_groups_cursor = trace.groups().len();
            let raw_lines_cursor = trace.lines().len();
            let raw_records_cursor = trace.records().len();
            let file_writes_cursor = file_write_parents(trace).len();
            let groups_before_link = settings_groups(trace).len();
            let task = cx.update(|cx| write::<First>(cx, "size", json!(13)));
            let _ = settle(cx, task);
            assert!(path.is_symlink());
            let updated: serde_json::Value =
                serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
            assert_eq!(updated["first"]["size"], 13);
            let task = cx.update(|cx| yard_settings::reset::<First>(cx, "size"));
            let _ = settle(cx, task);
            cx.read(|cx| assert_eq!(get::<First>(cx).size, First::default().size));
            {
                let all_settings_groups = settings_groups(trace);
                let all_file_writes = file_write_parents(trace);
                let write_group = all_settings_groups[groups_before_link..]
                    .iter()
                    .find(|g| g.name == "settings-write")
                    .expect("settings-write group must open");
                let reset_group = all_settings_groups[groups_before_link..]
                    .iter()
                    .find(|g| g.name == "settings-reset")
                    .expect("settings-reset group must open");
                assert_eq!(
                    &all_file_writes[file_writes_cursor..],
                    &[Some(write_group.id), Some(reset_group.id)],
                    "file-write must stay nested inside settings-write and settings-reset across the async work"
                );
            }
            fs::write(&target, b"{").unwrap();
            let before_warning = settings_diagnostics(trace).len();
            let task = cx.update(|cx| write::<First>(cx, "size", json!(15)));
            let _ = settle(cx, task);
            let all_diagnostics = settings_diagnostics(trace);
            assert_eq!(
                diagnostics_since(&all_diagnostics, before_warning, 1)[0].level,
                log::Level::Warn
            );
            let link_groups = trace.groups()[raw_groups_cursor..].to_vec();
            let link_lines = trace.lines()[raw_lines_cursor..].to_vec();
            let link_records = trace.records()[raw_records_cursor..].to_vec();
            assert!(
                link_groups.iter().any(|g| g.name == "file-write"),
                "{link_groups:#?}"
            );
            for g in &link_groups {
                let text = format!("{} {:?}", g.name, g.fields);
                assert!(
                    !text.contains(folder) && !text.contains(stem),
                    "resolved target leaked in {text}"
                );
            }
            for l in &link_lines {
                let text = format!("{} {:?}", l.message, l.fields);
                assert!(
                    !text.contains(folder) && !text.contains(stem),
                    "resolved target leaked in {text}"
                );
            }
            for r in &link_records {
                assert!(
                    !r.message.contains(folder) && !r.message.contains(stem),
                    "resolved target leaked in {}",
                    r.message
                );
            }

            let missing = "private-missing-target.json";
            let secret = "private-setting-value";
            fs::remove_file(&path).unwrap();
            symlink(missing, &path).unwrap();
            groups_cursor = settings_groups(trace).len();
            events_cursor = settings_events(trace).len();
            diagnostics_cursor = settings_diagnostics(trace).len();
            let (write_task, reset_task) = cx.update(|cx| {
                (
                    write::<First>(cx, "greeting", json!(secret)),
                    yard_settings::reset::<First>(cx, "greeting"),
                )
            });
            let _ = settle(cx, write_task);
            let _ = settle(cx, reset_task);
            let all_groups = settings_groups(trace);
            let all_events = settings_events(trace);
            let all_diagnostics = settings_diagnostics(trace);
            let diagnostics = diagnostics_since(&all_diagnostics, diagnostics_cursor, 2);
            let groups = groups_since(&all_groups, groups_cursor, 2);
            assert_write_group(&groups[0], "first", "greeting");
            assert_eq!(groups[1].name, "settings-reset");
            assert_eq!(groups[1].level, tracing::Level::INFO);
            for (diagnostic, group) in diagnostics.iter().zip(groups) {
                assert_eq!(diagnostic.level, log::Level::Warn);
                assert_eq!(diagnostic.group, Some(group.id));
            }
            let events = &all_events[events_cursor..];
            let rendered = format!("{diagnostics:?} {groups:?} {events:?}");
            for private in [missing, secret, temp.path().to_str().unwrap()] {
                assert!(!rendered.contains(private), "{rendered}");
            }
        }
        cx.quit();
        let groups_before_quit = settings_groups(trace).len();
        let diags_before_quit = settings_diagnostics(trace).len();
        let task = cx.update(|cx| write::<First>(cx, "size", json!(22)));
        assert_eq!(
            settle(cx, task),
            yard_settings::WriteOutcome::Refused(yard_settings::WriteRefusal::WriteFailed)
        );
        let all_groups = settings_groups(trace);
        let all_diagnostics = settings_diagnostics(trace);
        let group = &groups_since(&all_groups, groups_before_quit, 1)[0];
        assert_write_group(group, "first", "size");
        let warning = &diagnostics_since(&all_diagnostics, diags_before_quit, 1)[0];
        assert_eq!(warning.level, log::Level::Warn);
        assert_eq!(warning.group, Some(group.id));
    });
}
