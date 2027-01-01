use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup, TraceLine};
use yard_settings::{Settings, get, init, load, register};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-user-file-{}-{}-{nanos:x}",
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

fn settings_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_settings"))
        .collect()
}

fn settings_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_settings"))
        .collect()
}

fn settings_diagnostics(trace: &Trace) -> Vec<yard_log_capture::DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_settings"))
        .collect()
}

#[derive(serde::Deserialize, PartialEq, Debug)]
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

#[derive(serde::Deserialize, PartialEq, Debug)]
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

#[derive(serde::Deserialize, Default, PartialEq, Debug)]
#[serde(default)]
struct Third {
    flag: bool,
}

impl Settings for Third {
    const KEY: &'static str = "third";
}

#[derive(serde::Deserialize, PartialEq, Debug)]
#[serde(default)]
struct Fourth {
    count: u32,
}

impl Default for Fourth {
    fn default() -> Self {
        Self { count: 5 }
    }
}

impl Settings for Fourth {
    const KEY: &'static str = "fourth";
}

#[derive(serde::Deserialize, Default, PartialEq, Debug)]
#[serde(default)]
struct FirstDuplicate {
    count: u32,
}

impl Settings for FirstDuplicate {
    const KEY: &'static str = First::KEY;
}

fn assert_init_group(group: &TraceGroup) {
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-init");
    assert!(
        group.fields.is_empty(),
        "unexpected settings-init fields: {:#?}",
        group.fields
    );
}

fn assert_load_group(group: &TraceGroup, expected_path: &Path) {
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-load");
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected settings-load fields: {:#?}",
        group.fields
    );
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected settings-load path {display} (or {debug}), got {actual}"
    );
}

fn assert_register_group(group: &TraceGroup, expected_section: &str) {
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.id
    );
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-register");
    assert_eq!(
        group.fields,
        BTreeMap::from([("section".to_owned(), expected_section.to_owned())])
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

#[gpui::test]
fn user_file_operations_open_groups_and_log_every_contract_line(cx: &mut TestAppContext) {
    assert_eq!(FirstDuplicate::default().count, 0);
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        // 1. Missing file: `no settings file` at DEBUG in `settings-load{path}`.
        let missing_path = temp.path().join("missing/settings.json");
        cx.update(|cx| {
            init(cx);
            load(cx, missing_path.clone());
            register::<First>(cx);
        });
        cx.read(|cx| {
            let first = get::<First>(cx);
            assert_eq!(first.greeting, "hello");
            assert_eq!(first.size, 14);
            assert!(first.enabled);
        });
        assert!(!missing_path.exists());

        let (mut groups_cursor, mut events_cursor, mut diagnostics_cursor) = {
            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diagnostics = settings_diagnostics(trace);
            let [init_group, load_group, reg_group] = &groups[..] else {
                panic!("expected 3 groups, got {groups:#?}");
            };
            assert_init_group(init_group);
            assert_load_group(load_group, &missing_path);
            assert_register_group(reg_group, "first");

            let [store_created, no_file, registered] = &events[..] else {
                panic!("expected 3 events, got {events:#?}");
            };
            assert_debug_event(store_created, init_group.id, "store created", &[]);
            assert_debug_event(no_file, load_group.id, "no settings file", &[]);
            assert_debug_event(
                registered,
                reg_group.id,
                "registered",
                &[("from", "defaults")],
            );
            assert!(
                diagnostics.is_empty(),
                "expected no diagnostics, got {diagnostics:#?}"
            );
            (groups.len(), events.len(), diagnostics.len())
        };

        // 2. Unreadable directory, invalid JSON, and non-object JSON warn inside `settings-load`.
        let dir_path = temp.path().join("as_dir");
        fs::create_dir_all(&dir_path).unwrap();
        let invalid_json_path = temp.path().join("invalid.json");
        fs::write(&invalid_json_path, "not json").unwrap();
        let array_json_path = temp.path().join("array.json");
        fs::write(&array_json_path, "[1, 2, 3]").unwrap();

        for bad_path in [&dir_path, &invalid_json_path, &array_json_path] {
            let app = cx.new_app();
            app.update(|cx| {
                init(cx);
                load(cx, bad_path.clone());
                register::<First>(cx);
            });
            app.read(|cx| {
                assert_eq!(get::<First>(cx), &First::default());
            });

            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diagnostics = settings_diagnostics(trace);
            let [init_group, load_group, reg_group] = &groups[groups_cursor..] else {
                panic!(
                    "expected 3 groups for {}, got {:#?}",
                    bad_path.display(),
                    &groups[groups_cursor..]
                );
            };
            assert_init_group(init_group);
            assert_load_group(load_group, bad_path);
            assert_register_group(reg_group, "first");

            let [store_created, registered] = &events[events_cursor..] else {
                panic!(
                    "expected 2 events for {}, got {:#?}",
                    bad_path.display(),
                    &events[events_cursor..]
                );
            };
            assert_debug_event(store_created, init_group.id, "store created", &[]);
            assert_debug_event(
                registered,
                reg_group.id,
                "registered",
                &[("from", "defaults")],
            );

            let [diag] = &diagnostics[diagnostics_cursor..] else {
                panic!(
                    "expected 1 diagnostic for {}, got {:#?}",
                    bad_path.display(),
                    &diagnostics[diagnostics_cursor..]
                );
            };
            assert_eq!(diag.level, log::Level::Warn);
            assert_eq!(diag.group, Some(load_group.id));
            let Some(reason) = diag
                .message
                .strip_prefix("the settings file cannot be read: ")
            else {
                panic!("unexpected diagnostic message: {}", diag.message);
            };
            assert!(!reason.trim().is_empty());

            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }
        assert!(dir_path.is_dir());
        assert_eq!(fs::read_to_string(&invalid_json_path).unwrap(), "not json");
        assert_eq!(fs::read_to_string(&array_json_path).unwrap(), "[1, 2, 3]");

        // 3. Valid file: `loaded {sections=4}`, `from=file`, `from=defaults`, broken sections
        //    warn inside `settings-register{section}` before `registered {from=defaults}`,
        //    nothing logged for unknown keys, and duplicates log `ERROR`.
        let valid_path = temp.path().join("settings.json");
        fs::write(
            &valid_path,
            r#"{
                "undeclared_section": {"ignored": true},
                "first": {"greeting": "hi", "size": 20},
                "third": {"flag": "wrong"},
                "fourth": []
            }"#,
        )
        .unwrap();

        let app = cx.new_app();
        app.update(|cx| {
            init(cx);
            load(cx, valid_path.clone());
            register::<First>(cx);
            register::<Second>(cx);
            register::<Third>(cx);
            register::<Fourth>(cx);
            register::<First>(cx);
            register::<FirstDuplicate>(cx);
        });
        app.read(|cx| {
            let first = get::<First>(cx);
            assert_eq!(first.greeting, "hi");
            assert_eq!(first.size, 20);
            assert!(first.enabled);
            let second = get::<Second>(cx);
            assert_eq!(second.label, "panel");
            assert_eq!(second.limit, 3);
            let third = get::<Third>(cx);
            assert!(!third.flag);
            let fourth = get::<Fourth>(cx);
            assert_eq!(fourth.count, 5);
        });

        let groups = settings_groups(trace);
        let events = settings_events(trace);
        let diagnostics = settings_diagnostics(trace);
        let [
            init_group,
            load_group,
            first_group,
            second_group,
            third_group,
            fourth_group,
            dup_same_group,
            dup_other_group,
        ] = &groups[groups_cursor..]
        else {
            panic!("expected 8 groups, got {:#?}", &groups[groups_cursor..]);
        };
        assert_init_group(init_group);
        assert_load_group(load_group, &valid_path);
        assert_register_group(first_group, "first");
        assert_register_group(second_group, "second");
        assert_register_group(third_group, "third");
        assert_register_group(fourth_group, "fourth");
        assert_register_group(dup_same_group, "first");
        assert_register_group(dup_other_group, "first");

        let [
            store_created_event,
            loaded_event,
            first_registered,
            second_registered,
            third_registered,
            fourth_registered,
        ] = &events[events_cursor..]
        else {
            panic!("expected 6 events, got {:#?}", &events[events_cursor..]);
        };
        assert_debug_event(store_created_event, init_group.id, "store created", &[]);
        assert_debug_event(loaded_event, load_group.id, "loaded", &[("sections", "4")]);
        assert_debug_event(
            first_registered,
            first_group.id,
            "registered",
            &[("from", "file")],
        );
        assert_debug_event(
            second_registered,
            second_group.id,
            "registered",
            &[("from", "defaults")],
        );
        assert_debug_event(
            third_registered,
            third_group.id,
            "registered",
            &[("from", "defaults")],
        );
        assert_debug_event(
            fourth_registered,
            fourth_group.id,
            "registered",
            &[("from", "defaults")],
        );

        let [
            third_section_warning,
            fourth_section_warning,
            duplicate_same_type_error,
            duplicate_other_type_error,
        ] = &diagnostics[diagnostics_cursor..]
        else {
            panic!(
                "expected 4 diagnostics, got {:#?}",
                &diagnostics[diagnostics_cursor..]
            );
        };

        assert_eq!(third_section_warning.level, log::Level::Warn);
        assert_eq!(third_section_warning.group, Some(third_group.id));
        let Some(third_reason) = third_section_warning
            .message
            .strip_prefix("section third cannot be read: ")
        else {
            panic!(
                "unexpected diagnostic message: {}",
                third_section_warning.message
            );
        };
        assert!(!third_reason.trim().is_empty());
        assert!(
            third_section_warning.order < third_registered.order,
            "section warning must precede registered {{from=defaults}}"
        );

        assert_eq!(fourth_section_warning.level, log::Level::Warn);
        assert_eq!(fourth_section_warning.group, Some(fourth_group.id));
        let Some(fourth_reason) = fourth_section_warning
            .message
            .strip_prefix("section fourth cannot be read: ")
        else {
            panic!(
                "unexpected diagnostic message: {}",
                fourth_section_warning.message
            );
        };
        assert!(!fourth_reason.trim().is_empty());
        assert!(
            fourth_section_warning.order < fourth_registered.order,
            "section warning must precede registered {{from=defaults}}"
        );

        assert_eq!(duplicate_same_type_error.level, log::Level::Error);
        assert_eq!(duplicate_same_type_error.group, Some(dup_same_group.id));
        assert_eq!(
            duplicate_same_type_error.message,
            "section first is already registered"
        );

        assert_eq!(duplicate_other_type_error.level, log::Level::Error);
        assert_eq!(duplicate_other_type_error.group, Some(dup_other_group.id));
        assert_eq!(
            duplicate_other_type_error.message,
            "section first is already registered"
        );

        trace.assert_absent(&["undeclared_section"], "unknown key leaked into logs");
    });
}
