#![cfg(target_os = "macos")]

use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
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
            "yard-ui-font-{}-{}-{nanos:x}",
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

fn pixels(value: &str) -> f32 {
    text(value)
        .trim_end_matches("px")
        .trim_end()
        .parse()
        .unwrap_or_else(|_| panic!("expected a size in pixels, got {value}"))
}

fn fonts_app(cx: &TestAppContext) -> TestAppContext {
    TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(gpui_platform_apple::AppleTextSystem::new()),
    )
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

fn assert_font_keys(group: &TraceGroup) {
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["fallbacks", "family", "size"],
        "unexpected ui-font-apply fields: {:#?}",
        group.fields
    );
}

fn assert_font_group(group: &TraceGroup, app_init_id: u64) {
    assert_group(group, "ui-font-apply");
    assert_eq!(
        group.parent,
        Some(app_init_id),
        "ui-font-apply must sit inside the group open when apply_theme_setting is called"
    );
    assert_font_keys(group);
}

fn assert_font_fields(group: &TraceGroup, family: &str, size: f32) {
    assert_eq!(text(&group.fields["family"]), family);
    assert_eq!(pixels(&group.fields["size"]), size);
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

fn assert_check_group(group: &TraceGroup, family: &str) {
    assert_group(group, "ui-font-check");
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected ui-font-check fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["family"]), family);
}

fn no_check_group(groups: &[TraceGroup], cursor: usize) {
    let found: Vec<_> = groups[cursor..]
        .iter()
        .filter(|g| g.name == "ui-font-check")
        .collect();
    assert!(
        found.is_empty(),
        "expected no ui-font-check group, got {found:#?}"
    );
}

fn only_check_group(groups: &[TraceGroup], cursor: usize) -> &TraceGroup {
    let found: Vec<_> = groups[cursor..]
        .iter()
        .filter(|g| g.name == "ui-font-check")
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one ui-font-check group, got {found:#?}"
    );
    found[0]
}

fn assert_code_font_group(group: &TraceGroup, parent: Option<u64>, family: &str) {
    assert_group(group, "code-font-apply");
    assert_eq!(
        group.parent, parent,
        "code-font-apply must sit beside theme-apply"
    );
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["family"]), family);
}

fn scenario_groups<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
    app_init_id: u64,
    mode: &str,
    theme: &str,
) -> (&'a TraceGroup, &'a TraceGroup, &'a TraceGroup) {
    let end = groups.len().min(cursor + 10);
    let slice = &groups[cursor..end];
    let [
        init_g,
        load_g,
        watch_g,
        ui_init_g,
        bundled_g,
        register_g,
        applies @ ..,
    ] = slice
    else {
        panic!("expected 10 startup groups, got {slice:#?}");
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
    assert_font_group(font_g, app_init_id);
    assert_eq!(
        font_g.parent, apply_g.parent,
        "ui-font-apply must sit beside theme-apply"
    );
    let code_g = only(applies, "code-font-apply");
    assert_code_font_group(code_g, apply_g.parent, "Lilex");
    let density_g = only(applies, "density-apply");
    assert_group(density_g, "density-apply");
    assert_eq!(
        density_g.parent, apply_g.parent,
        "density-apply must sit beside theme-apply"
    );
    (apply_g, font_g, code_g)
}

fn change_groups<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
) -> (&'a TraceGroup, &'a TraceGroup, &'a TraceGroup) {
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
    let apply_g = only(applies, "theme-apply");
    assert_group(apply_g, "theme-apply");
    let font_g = only(applies, "ui-font-apply");
    assert_group(font_g, "ui-font-apply");
    assert_eq!(
        font_g.parent, apply_g.parent,
        "ui-font-apply must sit beside theme-apply"
    );
    assert_font_keys(font_g);
    let code_g = only(applies, "code-font-apply");
    assert_code_font_group(code_g, apply_g.parent, "Lilex");
    let density_g = only(applies, "density-apply");
    assert_group(density_g, "density-apply");
    assert_eq!(
        density_g.parent, apply_g.parent,
        "density-apply must sit beside theme-apply"
    );
    (apply_g, font_g, code_g)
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
fn ui_font_opens_ui_font_apply_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let mut groups_cursor = 0;
        let mut events_cursor = 0;
        let mut diagnostics_cursor = 0;

        // 1. No file: IBM Plex Sans at 16.
        let missing = temp.path().join("missing.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| startup(cx, &missing, None));
        app.read(|cx| {
            assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(16.));
        });
        assert!(!missing.exists());
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &missing,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "IBM Plex Sans", 16.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 2. Size between 6 and 100 applies.
        let sized = temp.path().join("sized.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &sized, Some(r#"{"theme": {"ui_font_size": 20}}"#)));
        app.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(20.)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &sized,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "IBM Plex Sans", 20.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 3. Size above 100 is clamped.
        let large = temp.path().join("large.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &large, Some(r#"{"theme": {"ui_font_size": 200}}"#)));
        app.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(100.)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &large,
                app_init,
                "system",
                "One Light",
            );
            assert_font_keys(font_g);
            let applied = assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(font_g.id));
            assert_eq!(warn.message, "ui_font_size 200 is clamped to 100");
            assert!(
                warn.order < applied.order,
                "the clamp WARN must precede `applied`"
            );
            no_check_group(&groups, groups_cursor);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 4. Size below 6 is clamped.
        let small = temp.path().join("small.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &small, Some(r#"{"theme": {"ui_font_size": 2}}"#)));
        app.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(6.)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &small,
                app_init,
                "system",
                "One Light",
            );
            assert_font_keys(font_g);
            let applied = assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(font_g.id));
            assert_eq!(warn.message, "ui_font_size 2 is clamped to 6");
            assert!(
                warn.order < applied.order,
                "the clamp WARN must precede `applied`"
            );
            no_check_group(&groups, groups_cursor);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 5. Installed family applies and checks in ui-font-check.
        let menlo = temp.path().join("menlo.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| {
            startup(
                cx,
                &menlo,
                Some(r#"{"theme": {"ui_font_family": "Menlo"}}"#),
            )
        });
        app.read(|cx| assert_eq!(yard_ui::ui_font(cx).family, "Menlo"));
        app.run_until_parked();
        app.read(|cx| assert_eq!(yard_ui::ui_font(cx).family, "Menlo"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &menlo,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "Menlo", 16.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let check_g = only_check_group(&groups, groups_cursor);
            assert_check_group(check_g, "Menlo");
            assert_only_event(
                &events_in_group(&events, events_cursor, check_g.id),
                "installed",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 6. Unknown family applies first, then falls back inside ui-font-check; size stays.
        let nope = temp.path().join("nope.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| {
            startup(
                cx,
                &nope,
                Some(r#"{"theme": {"ui_font_family": "Nope Sans", "ui_font_size": 20}}"#),
            )
        });
        app.read(|cx| {
            assert_eq!(yard_ui::ui_font(cx).family, "Nope Sans");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(20.));
        });
        app.run_until_parked();
        app.read(|cx| {
            assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(20.));
        });
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &nope,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "Nope Sans", 20.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let check_g = only_check_group(&groups, groups_cursor);
            assert_check_group(check_g, "Nope Sans");
            assert_only_event(
                &events_in_group(&events, events_cursor, check_g.id),
                "missing",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(check_g.id));
            assert_eq!(warn.message, "font Nope Sans is not installed");
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 7. Edit size while running.
        let edited = temp.path().join("edited.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &edited, Some(r#"{"theme": {"ui_font_size": 20}}"#)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &edited,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "IBM Plex Sans", 20.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }
        fs::write(&edited, r#"{"theme": {"ui_font_size": 24}}"#).unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(24.)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = change_groups(&groups, groups_cursor, &edited);
            assert_font_fields(font_g, "IBM Plex Sans", 24.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "unchanged",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 8. Edit leaving family and size unchanged.
        let same = temp.path().join("same.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &same, Some(r#"{"theme": {"ui_font_size": 20}}"#)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &same,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "IBM Plex Sans", 20.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }
        fs::write(&same, r#"{"theme": {"mode": "dark", "ui_font_size": 20}}"#).unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "One Dark");
            assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(20.));
        });
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = change_groups(&groups, groups_cursor, &same);
            assert_font_fields(font_g, "IBM Plex Sans", 20.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "unchanged",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "unchanged",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 9. Clamped size reported once.
        let clamped = temp.path().join("clamped.json");
        let app = fonts_app(cx);
        let app_init =
            app.update(|cx| startup(cx, &clamped, Some(r#"{"theme": {"ui_font_size": 200}}"#)));
        app.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(100.)));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &clamped,
                app_init,
                "system",
                "One Light",
            );
            assert_font_keys(font_g);
            let applied = assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(font_g.id));
            assert_eq!(warn.message, "ui_font_size 200 is clamped to 100");
            assert!(
                warn.order < applied.order,
                "the clamp WARN must precede `applied`"
            );
            no_check_group(&groups, groups_cursor);
            groups_cursor = groups.len();
            diagnostics_cursor = diagnostics.len();
        }
        fs::write(
            &clamped,
            r#"{"theme": {"ui_font_size": 200, "mode": "dark"}}"#,
        )
        .unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "One Dark");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(100.));
        });
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = change_groups(&groups, groups_cursor, &clamped);
            assert_font_fields(font_g, "IBM Plex Sans", 200.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "unchanged",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "unchanged",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 10. Uninstalled family reported once inside ui-font-check; unrelated change stays silent.
        let uninstalled = temp.path().join("uninstalled.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| {
            startup(
                cx,
                &uninstalled,
                Some(r#"{"theme": {"ui_font_family": "Nope Sans"}}"#),
            )
        });
        app.read(|cx| assert_eq!(yard_ui::ui_font(cx).family, "Nope Sans"));
        app.run_until_parked();
        app.read(|cx| assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = scenario_groups(
                &groups,
                groups_cursor,
                &uninstalled,
                app_init,
                "system",
                "One Light",
            );
            assert_font_fields(font_g, "Nope Sans", 16.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "applied",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "applied",
            );
            let check_g = only_check_group(&groups, groups_cursor);
            assert_check_group(check_g, "Nope Sans");
            assert_only_event(
                &events_in_group(&events, events_cursor, check_g.id),
                "missing",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(check_g.id));
            assert_eq!(warn.message, "font Nope Sans is not installed");
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }
        fs::write(
            &uninstalled,
            r#"{"theme": {"ui_font_family": "Nope Sans", "mode": "dark"}}"#,
        )
        .unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        app.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "One Dark");
            assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans");
        });
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, font_g, code_g) = change_groups(&groups, groups_cursor, &uninstalled);
            assert_font_fields(font_g, "Nope Sans", 16.);
            assert_only_event(
                &events_in_group(&events, events_cursor, font_g.id),
                "unchanged",
            );
            assert_only_event(
                &events_in_group(&events, events_cursor, code_g.id),
                "unchanged",
            );
            no_check_group(&groups, groups_cursor);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 11. Two windows do not check or warn a second time.
        let two_windows = temp.path().join("two-windows.json");
        let mut app = fonts_app(cx);
        app.update(|cx| {
            startup(
                cx,
                &two_windows,
                Some(r#"{"theme": {"ui_font_family": "Nope Sans"}}"#),
            );
        });
        app.add_window(|window, cx| {
            yard_ui::follow_appearance(window, cx);
            gpui::EmptyView
        });
        app.add_window(|window, cx| {
            yard_ui::follow_appearance(window, cx);
            gpui::EmptyView
        });
        app.run_until_parked();
        app.read(|cx| assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let check_g = only_check_group(&groups, groups_cursor);
            assert_check_group(check_g, "Nope Sans");
            assert_only_event(
                &events_in_group(&events, events_cursor, check_g.id),
                "missing",
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(check_g.id));
            assert_eq!(warn.message, "font Nope Sans is not installed");
        }
    });
}
