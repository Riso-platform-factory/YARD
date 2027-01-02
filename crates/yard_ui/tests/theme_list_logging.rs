use gpui::TestAppContext;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_ui::{choose_theme, theme_list};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-list-logging-{}-{}-{nanos:x}",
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

fn crate_of(target: &str) -> &str {
    target.split("::").next().unwrap_or(target)
}

fn watched(target: &str) -> bool {
    !target.starts_with("yard_ui::colors")
        && matches!(crate_of(target), "yard_ui" | "yard_settings")
}

fn watched_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| watched(&g.target))
        .collect()
}

fn watched_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| watched(&e.target))
        .collect()
}

fn watched_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| watched(&d.target))
        .collect()
}

fn startup(cx: &mut gpui::App, settings: &Path, content: &str, appearance: theme::Appearance) {
    fs::write(settings, content).unwrap();
    let app_init = tracing::info_span!("app-init");
    let _group = app_init.entered();
    yard_settings::init(cx);
    yard_settings::load(cx, settings.to_path_buf());
    yard_ui::init(cx);
    theme::SystemAppearance::global_mut(cx).0 = appearance;
    yard_ui::apply_theme_setting(cx);
}

fn choose_group<'a>(groups: &'a [TraceGroup], cursor: usize, name: &str) -> &'a TraceGroup {
    let choose: Vec<&TraceGroup> = groups[cursor..]
        .iter()
        .filter(|group| group.name == "theme-choose")
        .collect();
    assert_eq!(
        choose.len(),
        1,
        "expected one theme-choose group, got {choose:#?}"
    );
    let choose = choose[0];
    assert_eq!(choose.level, tracing::Level::INFO);
    assert!(
        choose.entered,
        "group {} was opened but never entered",
        choose.name
    );
    assert_eq!(
        choose.fields,
        BTreeMap::from([("name".to_owned(), name.to_owned())]),
        "theme-choose must hold only `name`"
    );
    choose
}

fn writes_inside(
    groups: &[TraceGroup],
    cursor: usize,
    choose_id: u64,
) -> Vec<(&TraceGroup, String)> {
    let mut writes = Vec::new();
    for group in &groups[cursor..] {
        if group.name != "settings-write" {
            continue;
        }
        assert_eq!(group.level, tracing::Level::INFO);
        assert!(
            group.entered,
            "group {} was opened but never entered",
            group.name
        );
        assert_eq!(
            group.parent,
            Some(choose_id),
            "settings-write must sit inside theme-choose"
        );
        assert_eq!(
            group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
            ["field", "section"],
            "unexpected settings-write fields: {:#?}",
            group.fields
        );
        assert_eq!(group.fields["section"], "theme");
        writes.push((group, group.fields["field"].clone()));
    }
    writes
}

fn assert_reloads(
    groups: &[TraceGroup],
    cursor: usize,
    writes: &[&TraceGroup],
    expected: usize,
    path: &Path,
) {
    let write_ids: BTreeSet<u64> = writes.iter().map(|group| group.id).collect();
    let reloads: Vec<&TraceGroup> = groups[cursor..]
        .iter()
        .filter(|group| group.name == "settings-reload")
        .collect();
    assert_eq!(
        reloads.len(),
        expected,
        "expected {expected} settings-reload groups, got {reloads:#?}"
    );
    for reload in reloads {
        assert_eq!(reload.level, tracing::Level::INFO);
        assert!(
            reload.entered,
            "group {} was opened but never entered",
            reload.name
        );
        assert!(
            reload
                .parent
                .is_some_and(|parent| write_ids.contains(&parent)),
            "settings-reload must sit inside a settings-write of the choice"
        );
        assert_eq!(
            reload.fields.keys().map(String::as_str).collect::<Vec<_>>(),
            ["path"],
            "unexpected settings-reload fields: {:#?}",
            reload.fields
        );
        let actual = &reload.fields["path"];
        let display = path.display().to_string();
        let debug = format!("{path:?}");
        assert!(
            actual == &display || actual == &debug,
            "expected settings-reload path {display} (or {debug}), got {actual}"
        );
    }
}

fn assert_chosen(events: &[TraceLine], cursor: usize, choose_id: u64, field: &str, mode: &str) {
    let matched: Vec<&TraceLine> = events[cursor..]
        .iter()
        .filter(|event| event.group == Some(choose_id))
        .collect();
    assert_eq!(
        matched.len(),
        1,
        "expected `theme chosen` alone inside theme-choose, got {matched:#?}"
    );
    let event = matched[0];
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, "theme chosen");
    assert_eq!(
        event.fields,
        BTreeMap::from([
            ("field".to_owned(), field.to_owned()),
            ("mode".to_owned(), mode.to_owned()),
        ])
    );
}

fn assert_only_choice_groups(groups: &[TraceGroup], cursor: usize) {
    for group in &groups[cursor..] {
        assert!(
            matches!(
                group.name.as_str(),
                "theme-choose"
                    | "settings-write"
                    | "settings-reload"
                    | "theme-apply"
                    | "ui-font-apply"
                    | "code-font-apply"
                    | "density-apply"
            ),
            "unexpected group: {group:#?}"
        );
    }
}

fn events_since(events: &[TraceLine], cursor: usize, expected: usize) {
    let matched: Vec<&TraceLine> = events[cursor..]
        .iter()
        .filter(|event| event.level != tracing::Level::TRACE)
        .collect();
    assert_eq!(
        matched.len(),
        expected,
        "expected {expected} events, got {matched:#?}"
    );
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

fn file_write_parents(trace: &Trace) -> Vec<Option<u64>> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.name == "file-write")
        .map(|g| g.parent)
        .collect()
}

struct ManagedModePolicy;

impl yard_settings::PolicySource for ManagedModePolicy {
    fn name(&self) -> &'static str {
        "test-mode-policy"
    }

    fn read(&self) -> yard_settings::PolicyRead {
        yard_settings::PolicyRead::Loaded(BTreeMap::from([(
            "ThemeMode".to_owned(),
            serde_json::json!("dark"),
        )]))
    }
}

#[gpui::test]
fn choose_theme_opens_theme_choose_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let dark = temp.path().join("dark.json");
        cx.update(|cx| {
            startup(
                cx,
                &dark,
                r#"{"theme": {"mode": "dark"}}"#,
                theme::Appearance::Light,
            )
        });
        let mut groups_cursor = watched_groups(trace).len();
        let mut events_cursor = watched_events(trace).len();
        let mut diagnostics_cursor = watched_diagnostics(trace).len();
        let mut file_writes_cursor = file_write_parents(trace).len();

        // 1. Reading the list logs nothing.
        cx.read(|cx| assert_eq!(theme_list(cx).len(), 2));
        cx.read(|cx| assert_eq!(theme_list(cx).len(), 2));
        assert_eq!(watched_groups(trace).len(), groups_cursor);
        assert_eq!(watched_events(trace).len(), events_cursor);
        assert_eq!(watched_diagnostics(trace).len(), diagnostics_cursor);

        // 2. Choosing One Light opens theme-choose{name=One Light} with one combined
        // settings-write{section="theme", field="light,mode"}, one file-write, and one reload.
        cx.update(|cx| choose_theme(cx, "One Light"));
        cx.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert_only_choice_groups(&groups, groups_cursor);
            let choose = choose_group(&groups, groups_cursor, "One Light");
            let writes = writes_inside(&groups, groups_cursor, choose.id);
            assert_eq!(
                writes.len(),
                1,
                "choosing a theme must open one settings-write: {writes:#?}"
            );
            assert_eq!(writes[0].1, "light,mode");
            assert_eq!(
                &file_writes[file_writes_cursor..],
                &[Some(writes[0].0.id)],
                "choosing a theme must replace settings.json once inside settings-write"
            );
            assert_reloads(&groups, groups_cursor, &[writes[0].0], 1, &dark);
            assert_chosen(&events, events_cursor, choose.id, "light", "light");
            assert!(
                groups[groups_cursor..]
                    .iter()
                    .any(|group| group.name == "theme-apply"),
                "the write must reach the theme setting at once"
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 3. A name the list never offered logs ERROR inside theme-choose.
        cx.update(|cx| choose_theme(cx, "Solarized"));
        cx.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let choose = choose_group(&groups, groups_cursor, "Solarized");
            assert_eq!(
                groups.len() - groups_cursor,
                1,
                "nothing but theme-choose may open"
            );
            events_since(&events, events_cursor, 0);
            let errors = diagnostics_since(&diagnostics, diagnostics_cursor, 1);
            assert_eq!(errors[0].level, log::Level::Error);
            assert_eq!(errors[0].group, Some(choose.id));
            assert_eq!(errors[0].message, "theme Solarized is not registered");
        }

        // 4. `mode` is system and system is dark: choosing One Dark writes `dark` only.
        let system = temp.path().join("system.json");
        let app = cx.new_app();
        app.update(|cx| {
            startup(
                cx,
                &system,
                r#"{"theme": {"mode": "system"}}"#,
                theme::Appearance::Dark,
            )
        });
        groups_cursor = watched_groups(trace).len();
        events_cursor = watched_events(trace).len();
        diagnostics_cursor = watched_diagnostics(trace).len();
        app.update(|cx| choose_theme(cx, "One Dark"));
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            assert_only_choice_groups(&groups, groups_cursor);
            let choose = choose_group(&groups, groups_cursor, "One Dark");
            let writes = writes_inside(&groups, groups_cursor, choose.id);
            assert_eq!(writes.len(), 1, "{writes:#?}");
            assert_eq!(writes[0].1, "dark");
            assert_reloads(&groups, groups_cursor, &[writes[0].0], 1, &system);
            assert_chosen(&events, events_cursor, choose.id, "dark", "system");
            assert!(
                groups[groups_cursor..]
                    .iter()
                    .any(|group| group.name == "theme-apply"),
                "the write must reach the theme setting at once"
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
        }

        // 5. Managed `mode` refuses the combined write once and writes nothing.
        let managed = temp.path().join("managed.json");
        let managed_app = cx.new_app();
        managed_app.update(|cx| {
            fs::write(&managed, r#"{"theme": {"mode": "dark"}}"#).unwrap();
            yard_settings::init(cx);
            yard_settings::load(cx, managed.clone());
            yard_settings::load_policies(cx, &ManagedModePolicy);
            yard_ui::init(cx);
            theme::SystemAppearance::global_mut(cx).0 = theme::Appearance::Light;
            yard_ui::apply_theme_setting(cx);
        });
        groups_cursor = watched_groups(trace).len();
        events_cursor = watched_events(trace).len();
        diagnostics_cursor = watched_diagnostics(trace).len();
        file_writes_cursor = file_write_parents(trace).len();
        managed_app.update(|cx| choose_theme(cx, "One Light"));
        managed_app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            let choose = choose_group(&groups, groups_cursor, "One Light");
            let writes = writes_inside(&groups, groups_cursor, choose.id);
            assert_eq!(writes.len(), 1, "{writes:#?}");
            assert_eq!(writes[0].1, "light,mode");
            assert!(
                file_writes[file_writes_cursor..].is_empty(),
                "managed refusal must not replace settings.json"
            );
            assert_reloads(&groups, groups_cursor, &[writes[0].0], 0, &managed);
            events_since(&events, events_cursor, 1);
            let matched: Vec<_> = events[events_cursor..]
                .iter()
                .filter(|event| event.level != tracing::Level::TRACE)
                .collect();
            assert_eq!(matched[0].group, Some(writes[0].0.id));
            assert_eq!(matched[0].level, tracing::Level::INFO);
            assert_eq!(matched[0].message, "refused");
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
        }
    });
}
