use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-density-{}-{}-{nanos:x}",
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

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(value)
}

fn density(cx: &gpui::App) -> theme::UiDensity {
    theme::theme_settings(cx).ui_density(cx)
}

fn startup(cx: &mut gpui::App, settings: &Path, content: Option<&str>) -> u64 {
    if let Some(content) = content {
        fs::write(settings, content).unwrap();
    }
    let app_init = tracing::info_span!("app-init");
    let app_init_id = app_init.id().unwrap().into_u64();
    {
        let _group = app_init.entered();
        yard_settings::init(cx);
        yard_settings::load(cx, settings.to_path_buf());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
    }
    app_init_id
}

fn assert_group(group: &TraceGroup, name: &str) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, name);
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
}

fn assert_path_group(group: &TraceGroup, name: &str, expected_path: &Path) {
    assert_group(group, name);
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected {name} fields: {:#?}",
        group.fields
    );
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected {name} path {display} (or {debug}), got {actual}"
    );
}

fn assert_apply_group(group: &TraceGroup, app_init_id: u64, mode: &str, theme: &str) {
    assert_group(group, "theme-apply");
    assert_eq!(
        group.parent,
        Some(app_init_id),
        "theme-apply must sit inside the group open when apply_theme_setting is called"
    );
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["mode", "theme"],
        "unexpected theme-apply fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["mode"]), mode);
    assert_eq!(text(&group.fields["theme"]), theme);
}

fn assert_density_keys(group: &TraceGroup) {
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["density"],
        "unexpected density-apply fields: {:#?}",
        group.fields
    );
}

fn assert_density_group(group: &TraceGroup, app_init_id: u64) {
    assert_group(group, "density-apply");
    assert_eq!(
        group.parent,
        Some(app_init_id),
        "density-apply must sit inside the group open when apply_theme_setting is called"
    );
    assert_density_keys(group);
}

fn assert_density_fields(group: &TraceGroup, density: &str) {
    assert_density_keys(group);
    assert_eq!(text(&group.fields["density"]), density);
}

fn only<'a>(rest: &'a [TraceGroup], name: &str) -> &'a TraceGroup {
    let mut found = rest.iter().filter(|group| group.name == name);
    let Some(group) = found.next() else {
        panic!("no {name} group in {rest:#?}");
    };
    assert!(
        found.next().is_none(),
        "more than one {name} group in {rest:#?}"
    );
    group
}

fn scenario_groups<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
    app_init_id: u64,
    mode: &str,
    theme: &str,
) -> (&'a TraceGroup, &'a TraceGroup, &'a TraceGroup) {
    let [
        init_g,
        load_g,
        watch_g,
        ui_init_g,
        bundled_g,
        register_g,
        applies @ ..,
    ] = &groups[cursor..]
    else {
        panic!("expected 10 groups, got {:#?}", &groups[cursor..]);
    };
    assert_eq!(
        applies.len(),
        4,
        "expected theme-apply, ui-font-apply, code-font-apply and density-apply, got {applies:#?}"
    );
    assert_group(init_g, "settings-init");
    assert!(
        init_g.fields.is_empty(),
        "unexpected settings-init fields: {:#?}",
        init_g.fields
    );
    assert_path_group(load_g, "settings-load", path);
    assert_group(watch_g, "settings-watch");
    assert!(
        watch_g.fields.is_empty(),
        "unexpected settings-watch fields: {:#?}",
        watch_g.fields
    );
    assert_group(ui_init_g, "ui-init");
    assert_group(bundled_g, "theme-load");
    assert_eq!(bundled_g.parent, Some(ui_init_g.id));
    assert_eq!(bundled_g.fields["source"], "bundled");
    assert_eq!(bundled_g.fields["count"], "2");
    assert!(
        ui_init_g.fields.is_empty(),
        "unexpected ui-init fields: {:#?}",
        ui_init_g.fields
    );
    assert_group(register_g, "settings-register");
    assert_eq!(
        register_g.fields,
        BTreeMap::from([("section".to_owned(), "theme".to_owned())])
    );
    let apply_g = only(applies, "theme-apply");
    assert_apply_group(apply_g, app_init_id, mode, theme);
    let font_g = only(applies, "ui-font-apply");
    assert_group(font_g, "ui-font-apply");
    assert_eq!(
        font_g.parent, apply_g.parent,
        "ui-font-apply must sit beside theme-apply"
    );
    let code_g = only(applies, "code-font-apply");
    assert_group(code_g, "code-font-apply");
    assert_eq!(
        code_g.parent, apply_g.parent,
        "code-font-apply must sit beside theme-apply"
    );
    assert_eq!(
        code_g.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        code_g.fields
    );
    assert_eq!(code_g.fields["family"].trim_matches('"'), "Lilex");
    let density_g = only(applies, "density-apply");
    assert_density_group(density_g, app_init_id);
    assert_eq!(
        density_g.parent, apply_g.parent,
        "density-apply must sit beside theme-apply"
    );
    (watch_g, register_g, density_g)
}

fn change_groups<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
    watch_id: u64,
) -> &'a TraceGroup {
    let [reload_g, applies @ ..] = &groups[cursor..] else {
        panic!(
            "expected settings-reload, theme-apply, ui-font-apply, code-font-apply and density-apply, got {:#?}",
            &groups[cursor..]
        );
    };
    assert_eq!(
        applies.len(),
        4,
        "expected theme-apply, ui-font-apply, code-font-apply and density-apply, got {applies:#?}"
    );
    assert_path_group(reload_g, "settings-reload", path);
    assert_eq!(
        reload_g.parent,
        Some(watch_id),
        "settings-reload must sit inside settings-watch"
    );
    let apply_g = only(applies, "theme-apply");
    assert_group(apply_g, "theme-apply");
    let font_g = only(applies, "ui-font-apply");
    assert_group(font_g, "ui-font-apply");
    let code_g = only(applies, "code-font-apply");
    assert_group(code_g, "code-font-apply");
    assert_eq!(
        code_g.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        code_g.fields
    );
    assert_eq!(code_g.fields["family"].trim_matches('"'), "Lilex");
    let density_g = only(applies, "density-apply");
    assert_group(density_g, "density-apply");
    assert_density_keys(density_g);
    for group in [apply_g, font_g, code_g, density_g] {
        assert_eq!(
            group.parent,
            Some(watch_id),
            "{} must sit inside settings-watch",
            group.name
        );
    }
    density_g
}

fn unreadable_change_group<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
    watch_id: u64,
) -> &'a TraceGroup {
    let [reload_g] = &groups[cursor..] else {
        panic!(
            "expected settings-reload alone, got {:#?}",
            &groups[cursor..]
        );
    };
    assert_path_group(reload_g, "settings-reload", path);
    assert_eq!(
        reload_g.parent,
        Some(watch_id),
        "settings-reload must sit inside settings-watch"
    );
    reload_g
}

fn events_in_group(events: &[TraceLine], cursor: usize, group: u64) -> Vec<&TraceLine> {
    events[cursor..]
        .iter()
        .filter(|event| event.group == Some(group))
        .collect()
}

fn assert_only_event<'a>(events: &[&'a TraceLine], message: &str) -> &'a TraceLine {
    assert_eq!(
        events.len(),
        1,
        "expected `{message}` alone in the group, got {events:#?}"
    );
    let event = events[0];
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, message);
    assert!(
        event.fields.is_empty(),
        "unexpected {message} fields: {:#?}",
        event.fields
    );
    event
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

#[gpui::test]
fn density_opens_density_apply_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let mut groups_cursor = 0;
        let mut events_cursor = 0;
        let mut diagnostics_cursor = 0;

        // 1. No file: default density.
        let missing = temp.path().join("missing.json");
        let app_init = cx.update(|cx| startup(cx, &missing, None));
        cx.read(|cx| assert_eq!(density(cx), theme::UiDensity::Default));
        assert!(!missing.exists());
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &missing,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "default");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 2. Section without `ui_density`.
        let plain = temp.path().join("plain.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &plain, Some(r#"{"theme": {"mode": "light"}}"#)));
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Default));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &plain,
                app_init,
                "light",
                "One Light",
            );
            assert_density_fields(density_g, "default");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 3. `compact`.
        let compact = temp.path().join("compact.json");
        let app = cx.new_app();
        let app_init = app.update(|cx| {
            startup(
                cx,
                &compact,
                Some(r#"{"theme": {"ui_density": "compact"}}"#),
            )
        });
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Compact));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &compact,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "compact");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 4. `comfortable`.
        let comfortable = temp.path().join("comfortable.json");
        let app = cx.new_app();
        let app_init = app.update(|cx| {
            startup(
                cx,
                &comfortable,
                Some(r#"{"theme": {"ui_density": "comfortable"}}"#),
            )
        });
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Comfortable));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &comfortable,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "comfortable");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 5. Invalid value warns inside settings-register, then `applied` for defaults.
        let huge = temp.path().join("huge.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &huge, Some(r#"{"theme": {"ui_density": "huge"}}"#)));
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Default));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, register_g, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &huge,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "default");
            let applied = assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(register_g.id));
            let Some(reason) = warn.message.strip_prefix("section theme cannot be read: ") else {
                panic!("unexpected diagnostic message: {}", warn.message);
            };
            assert!(!reason.trim().is_empty());
            assert!(
                warn.order < applied.order,
                "the settings engine's WARN must precede `applied`"
            );
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 6. Edit density while running.
        let edited = temp.path().join("edited.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &edited, Some(r#"{"theme": {"ui_density": "default"}}"#)));
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Default));
        let watch_id = {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (watch_g, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &edited,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "default");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
            watch_g.id
        };
        fs::write(&edited, r#"{"theme": {"ui_density": "compact"}}"#).unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Compact));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let density_g = change_groups(&groups, groups_cursor, &edited, watch_id);
            assert_density_fields(density_g, "compact");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 7. Edit only theme: density is `unchanged`.
        let same = temp.path().join("same.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &same, Some(r#"{"theme": {"ui_density": "compact"}}"#)));
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Compact));
        let watch_id = {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (watch_g, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &same,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "compact");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
            watch_g.id
        };
        fs::write(
            &same,
            r#"{"theme": {"mode": "dark", "ui_density": "compact"}}"#,
        )
        .unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "One Dark");
            assert_eq!(density(cx), theme::UiDensity::Compact);
        });
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let density_g = change_groups(&groups, groups_cursor, &same, watch_id);
            assert_density_fields(density_g, "compact");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "unchanged",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 8. Edit to invalid density warns inside settings-reload, no apply group.
        let broken = temp.path().join("broken.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &broken, Some(r#"{"theme": {"ui_density": "compact"}}"#)));
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Compact));
        let watch_id = {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (watch_g, _, density_g) = scenario_groups(
                &groups,
                groups_cursor,
                &broken,
                app_init,
                "system",
                "One Light",
            );
            assert_density_fields(density_g, "compact");
            assert_only_event(
                &events_in_group(&events, events_cursor, density_g.id),
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            diagnostics_cursor = diagnostics.len();
            watch_g.id
        };
        fs::write(&broken, r#"{"theme": {"ui_density": "huge"}}"#).unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| assert_eq!(density(cx), theme::UiDensity::Compact));
        {
            let groups = watched_groups(trace);
            let diagnostics = watched_diagnostics(trace);
            let reload_g = unreadable_change_group(&groups, groups_cursor, &broken, watch_id);
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(reload_g.id));
            let Some(reason) = warn.message.strip_prefix("section theme cannot be read: ") else {
                panic!("unexpected diagnostic message: {}", warn.message);
            };
            assert!(!reason.trim().is_empty());
        }
    });
}
