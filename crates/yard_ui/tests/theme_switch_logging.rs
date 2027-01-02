use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_ui::{active_theme, apply_theme_setting};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-switch-{}-{}-{nanos:x}",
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

fn startup(cx: &mut gpui::App, settings: &Path) -> u64 {
    let app_init = tracing::info_span!("app-init");
    let app_init_id = app_init.id().unwrap().into_u64();
    {
        let _group = app_init.entered();
        yard_settings::init(cx);
        yard_settings::load(cx, settings.to_path_buf());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        apply_theme_setting(cx);
    }
    app_init_id
}

fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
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

fn assert_load_group(group: &TraceGroup, expected_path: &Path) {
    assert_group(group, "settings-load");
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

fn assert_watch_group(group: &TraceGroup, app_init_id: u64) {
    assert_group(group, "settings-watch");
    assert_eq!(
        group.parent,
        Some(app_init_id),
        "settings-watch must sit inside the group open when watch is called"
    );
    assert!(
        group.fields.is_empty(),
        "unexpected settings-watch fields: {:#?}",
        group.fields
    );
}

fn assert_register_group(group: &TraceGroup, expected_section: &str) {
    assert_group(group, "settings-register");
    assert_eq!(
        group.fields,
        BTreeMap::from([("section".to_owned(), expected_section.to_owned())])
    );
}

fn assert_apply_group(group: &TraceGroup, parent: u64, mode: &str, theme: &str) {
    assert_group(group, "theme-apply");
    assert_eq!(
        group.parent,
        Some(parent),
        "theme-apply must sit inside the group open when the theme is applied"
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

fn assert_reload_group(group: &TraceGroup, expected_path: &Path, watch_group: u64) {
    assert_group(group, "settings-reload");
    assert_eq!(
        group.parent,
        Some(watch_group),
        "settings-reload must belong to settings-watch"
    );
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["path"],
        "unexpected settings-reload fields: {:#?}",
        group.fields
    );
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected settings-reload path {display} (or {debug}), got {actual}"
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

fn assert_apply_line<'a>(events: &[&'a TraceLine], group: u64, message: &str) -> &'a TraceLine {
    assert_eq!(
        events.len(),
        1,
        "expected `{message}` alone inside theme-apply, got {events:#?}"
    );
    let event = events[0];
    assert_eq!(event.group, Some(group));
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, message);
    assert!(
        event.fields.is_empty(),
        "unexpected {message} fields: {:#?}",
        event.fields
    );
    event
}

fn assert_section_warn(diagnostic: &DiagnosticRecord, group: u64, section: &str) {
    assert_eq!(diagnostic.level, log::Level::Warn);
    assert_eq!(diagnostic.group, Some(group));
    let prefix = format!("section {section} cannot be read: ");
    let Some(reason) = diagnostic.message.strip_prefix(&prefix) else {
        panic!("unexpected diagnostic message: {}", diagnostic.message);
    };
    assert!(!reason.trim().is_empty());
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

fn events_in_group(events: &[TraceLine], cursor: usize, group: u64) -> Vec<&TraceLine> {
    events[cursor..]
        .iter()
        .filter(|event| event.group == Some(group))
        .collect()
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

fn only_event<'a>(events: &[&'a TraceLine], group: u64) -> &'a TraceLine {
    let mut found = events.iter().copied().filter(|e| e.group == Some(group));
    let Some(event) = found.next() else {
        panic!("no event for group {group} in {events:#?}");
    };
    assert!(
        found.next().is_none(),
        "more than one event for group {group} in {events:#?}"
    );
    event
}

fn assert_code_font_group(group: &TraceGroup, parent: Option<u64>, family: &str) {
    assert_group(group, "code-font-apply");
    assert_eq!(group.parent, parent);
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        group.fields
    );
    assert_eq!(group.fields["family"].trim_matches('"'), family);
}

#[allow(clippy::too_many_arguments)]
fn reload_then_apply<'a>(
    groups: &'a [TraceGroup],
    cursor: usize,
    path: &Path,
    watch_id: u64,
    mode: &str,
    theme: &str,
) -> (
    &'a TraceGroup,
    &'a TraceGroup,
    &'a TraceGroup,
    &'a TraceGroup,
    &'a TraceGroup,
) {
    let [reload, applies @ ..] = &groups[cursor..] else {
        panic!(
            "expected settings-reload, theme-apply, ui-font-apply, code-font-apply, and density-apply, got {:#?}",
            &groups[cursor..]
        );
    };
    assert_eq!(
        applies.len(),
        4,
        "expected theme-apply, ui-font-apply, code-font-apply, and density-apply, got {applies:#?}"
    );
    assert_reload_group(reload, path, watch_id);
    let apply = only(applies, "theme-apply");
    let font = only(applies, "ui-font-apply");
    let code = only(applies, "code-font-apply");
    let density = only(applies, "density-apply");
    assert_apply_group(apply, watch_id, mode, theme);
    assert_group(font, "ui-font-apply");
    assert_eq!(font.parent, Some(watch_id));
    assert_code_font_group(code, Some(watch_id), "Lilex");
    assert_group(density, "density-apply");
    assert_eq!(density.parent, Some(watch_id));
    (reload, apply, font, code, density)
}

#[gpui::test]
fn theme_switch_opens_theme_apply_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let mut diagnostics_cursor = 0;

        // 1. Startup with no file.
        let path = temp.path().join("settings.json");
        let app_init = cx.update(|cx| startup(cx, &path));
        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        let (watch_id, mut groups_cursor, mut events_cursor) = {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let [
                init_g,
                load_g,
                watch_g,
                ui_init_g,
                bundled_g,
                register_g,
                applies @ ..,
            ] = &groups[..]
            else {
                panic!("expected 10 startup groups, got {groups:#?}");
            };
            assert_eq!(
                applies.len(),
                4,
                "expected theme-apply, ui-font-apply, code-font-apply, and density-apply, got {applies:#?}"
            );
            assert_group(init_g, "settings-init");
            assert!(
                init_g.fields.is_empty(),
                "unexpected settings-init fields: {:#?}",
                init_g.fields
            );
            assert_load_group(load_g, &path);
            assert_watch_group(watch_g, app_init);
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
            assert_register_group(register_g, "theme");
            let apply_g = only(applies, "theme-apply");
            let font_g = only(applies, "ui-font-apply");
            let code_g = only(applies, "code-font-apply");
            let density_g = only(applies, "density-apply");
            assert_apply_group(apply_g, app_init, "system", "One Light");
            assert_group(font_g, "ui-font-apply");
            assert_eq!(font_g.parent, Some(app_init));
            assert_code_font_group(code_g, Some(app_init), "Lilex");
            assert_group(density_g, "density-apply");
            assert_eq!(density_g.parent, Some(app_init));
            let started = events_in_group(&events, 0, watch_g.id);
            assert_eq!(
                started.len(),
                1,
                "expected `started` alone inside settings-watch, got {started:#?}"
            );
            assert_debug_event(started[0], watch_g.id, "started", &[]);
            assert_apply_line(
                &events_in_group(&events, 0, apply_g.id),
                apply_g.id,
                "applied",
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            diagnostics_cursor = diagnostics.len();
            (watch_g.id, groups.len(), events.len())
        };

        // 2. Edit switches the theme.
        fs::write(&path, r#"{"theme": {"mode": "dark"}}"#).unwrap();
        tick(cx);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (reload, apply_g, font_g, code_g, density_g) =
                reload_then_apply(&groups, groups_cursor, &path, watch_id, "dark", "One Dark");
            let matched = events_since(&events, events_cursor, 6);
            assert_debug_event(matched[0], reload.id, "changed", &[("section", "theme")]);
            assert_debug_event(matched[1], reload.id, "reloaded", &[("changed", "1")]);
            let applied = assert_apply_line(&matched[2..3], apply_g.id, "applied");
            assert_debug_event(only_event(&matched, font_g.id), font_g.id, "unchanged", &[]);
            assert_debug_event(only_event(&matched, code_g.id), code_g.id, "unchanged", &[]);
            assert_debug_event(
                only_event(&matched, density_g.id),
                density_g.id,
                "unchanged",
                &[],
            );
            assert!(
                matched[1].order < applied.order,
                "the apply must run after the read that changed the section"
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 3. Same chosen theme logs `unchanged`.
        fs::write(&path, r#"{"theme": {"mode": "dark", "light": "One Dark"}}"#).unwrap();
        tick(cx);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (reload, apply_g, font_g, code_g, density_g) =
                reload_then_apply(&groups, groups_cursor, &path, watch_id, "dark", "One Dark");
            let matched = events_since(&events, events_cursor, 6);
            assert_debug_event(matched[0], reload.id, "changed", &[("section", "theme")]);
            assert_debug_event(matched[1], reload.id, "reloaded", &[("changed", "1")]);
            assert_apply_line(&matched[2..3], apply_g.id, "unchanged");
            assert_debug_event(only_event(&matched, font_g.id), font_g.id, "unchanged", &[]);
            assert_debug_event(only_event(&matched, code_g.id), code_g.id, "unchanged", &[]);
            assert_debug_event(
                only_event(&matched, density_g.id),
                density_g.id,
                "unchanged",
                &[],
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 4. Unregistered name warns inside theme-apply.
        fs::write(&path, r#"{"theme": {"mode": "dark", "dark": "Solarized"}}"#).unwrap();
        tick(cx);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (reload, apply_g, font_g, code_g, density_g) =
                reload_then_apply(&groups, groups_cursor, &path, watch_id, "dark", "Solarized");
            let matched = events_since(&events, events_cursor, 5);
            assert_debug_event(matched[0], reload.id, "changed", &[("section", "theme")]);
            assert_debug_event(matched[1], reload.id, "reloaded", &[("changed", "1")]);
            assert_debug_event(only_event(&matched, font_g.id), font_g.id, "unchanged", &[]);
            assert_debug_event(only_event(&matched, code_g.id), code_g.id, "unchanged", &[]);
            assert_debug_event(
                only_event(&matched, density_g.id),
                density_g.id,
                "unchanged",
                &[],
            );
            assert!(
                events_in_group(&events, events_cursor, apply_g.id).is_empty(),
                "nothing is applied when the theme stays"
            );
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(apply_g.id));
            assert_eq!(warn.message, "theme Solarized is not registered");
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 5. Unreadable section warns inside settings-reload; no theme-apply opens.
        fs::write(&path, r#"{"theme": {"mode": "dim"}}"#).unwrap();
        tick(cx);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let reload = &groups_since(&groups, groups_cursor, 1)[0];
            assert_reload_group(reload, &path, watch_id);
            let matched = events_since(&events, events_cursor, 1);
            assert_debug_event(matched[0], reload.id, "reloaded", &[("changed", "0")]);
            let warn = &diagnostics_since(&diagnostics, diagnostics_cursor, 1)[0];
            assert_section_warn(warn, reload.id, "theme");
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // Same content again does nothing.
        tick(cx);
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            groups_since(&groups, groups_cursor, 0);
            events_since(&events, events_cursor, 0);
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
        }

        // 6. File deleted: defaults come back.
        fs::remove_file(&path).unwrap();
        tick(cx);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (reload, apply_g, font_g, code_g, density_g) = reload_then_apply(
                &groups,
                groups_cursor,
                &path,
                watch_id,
                "system",
                "One Light",
            );
            let matched = events_since(&events, events_cursor, 6);
            assert_debug_event(matched[0], reload.id, "changed", &[("section", "theme")]);
            assert_debug_event(matched[1], reload.id, "reloaded", &[("changed", "1")]);
            let applied = assert_apply_line(&matched[2..3], apply_g.id, "applied");
            assert_debug_event(only_event(&matched, font_g.id), font_g.id, "unchanged", &[]);
            assert_debug_event(only_event(&matched, code_g.id), code_g.id, "unchanged", &[]);
            assert_debug_event(
                only_event(&matched, density_g.id),
                density_g.id,
                "unchanged",
                &[],
            );
            assert!(
                matched[1].order < applied.order,
                "the apply must run after the read that changed the section"
            );
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
        }
    });
}
