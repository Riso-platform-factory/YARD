use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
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
            "yard-ui-theme-setting-{}-{}-{nanos:x}",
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
    assert_eq!(group.fields["mode"], mode);
    assert_eq!(group.fields["theme"], theme);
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
) -> (&'a TraceGroup, &'a TraceGroup) {
    let [
        init_g,
        load_g,
        ui_init_g,
        bundled_g,
        register_g,
        applies @ ..,
    ] = &groups[cursor..]
    else {
        panic!("expected 9 groups, got {:#?}", &groups[cursor..]);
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
    assert_load_group(load_g, path);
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
    let font_g = only(applies, "ui-font-apply");
    let code_g = only(applies, "code-font-apply");
    let density_g = only(applies, "density-apply");
    assert_apply_group(apply_g, app_init_id, mode, theme);
    assert_group(font_g, "ui-font-apply");
    assert_eq!(font_g.parent, Some(app_init_id));
    assert_group(code_g, "code-font-apply");
    assert_eq!(code_g.parent, Some(app_init_id));
    assert_eq!(
        code_g.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        code_g.fields
    );
    assert_eq!(code_g.fields["family"].trim_matches('"'), "Lilex");
    assert_group(density_g, "density-apply");
    assert_eq!(density_g.parent, Some(app_init_id));
    (register_g, apply_g)
}

fn events_in_group(events: &[TraceLine], cursor: usize, group: u64) -> Vec<&TraceLine> {
    events[cursor..]
        .iter()
        .filter(|event| event.group == Some(group))
        .collect()
}

fn assert_applied<'a>(events: &[&'a TraceLine]) -> &'a TraceLine {
    assert_eq!(
        events.len(),
        1,
        "expected `applied` alone inside theme-apply, got {events:#?}"
    );
    let applied = events[0];
    assert_eq!(applied.level, tracing::Level::DEBUG);
    assert_eq!(applied.message, "applied");
    assert!(
        applied.fields.is_empty(),
        "unexpected applied fields: {:#?}",
        applied.fields
    );
    applied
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
fn theme_setting_opens_theme_apply_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let mut groups_cursor = 0;
        let mut events_cursor = 0;
        let mut diagnostics_cursor = 0;

        // 1. No file: defaults hold.
        let missing = temp.path().join("missing.json");
        let app_init = cx.update(|cx| startup(cx, &missing, None));
        cx.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Light"));
        assert!(!missing.exists());
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, apply_g) = scenario_groups(
                &groups,
                groups_cursor,
                &missing,
                app_init,
                "system",
                "One Light",
            );
            assert_applied(&events_in_group(&events, events_cursor, apply_g.id));
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 2. `mode` chooses a registered theme.
        let light = temp.path().join("light.json");
        let app = cx.new_app();
        let app_init =
            app.update(|cx| startup(cx, &light, Some(r#"{"theme": {"mode": "light"}}"#)));
        app.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Light"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, apply_g) = scenario_groups(
                &groups,
                groups_cursor,
                &light,
                app_init,
                "light",
                "One Light",
            );
            assert_applied(&events_in_group(&events, events_cursor, apply_g.id));
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 3. `mode=dark` uses the name in `dark`.
        let named = temp.path().join("named.json");
        let app = cx.new_app();
        let app_init = app.update(|cx| {
            startup(
                cx,
                &named,
                Some(r#"{"theme": {"mode": "dark", "dark": "One Light"}}"#),
            )
        });
        app.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Light"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, apply_g) = scenario_groups(
                &groups,
                groups_cursor,
                &named,
                app_init,
                "dark",
                "One Light",
            );
            assert_applied(&events_in_group(&events, events_cursor, apply_g.id));
            diagnostics_since(&diagnostics, diagnostics_cursor, 0);
            groups_cursor = groups.len();
            events_cursor = events.len();
            diagnostics_cursor = diagnostics.len();
        }

        // 4. Unregistered name keeps One Dark and warns inside theme-apply.
        let solarized = temp.path().join("solarized.json");
        let app = cx.new_app();
        let app_init = app.update(|cx| {
            startup(
                cx,
                &solarized,
                Some(r#"{"theme": {"mode": "light", "light": "Solarized"}}"#),
            )
        });
        app.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Dark"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (_, apply_g) = scenario_groups(
                &groups,
                groups_cursor,
                &solarized,
                app_init,
                "light",
                "Solarized",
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

        // 5. Invalid `mode` warns inside settings-register, then `applied` for defaults.
        let dim = temp.path().join("dim.json");
        let app = cx.new_app();
        let app_init = app.update(|cx| startup(cx, &dim, Some(r#"{"theme": {"mode": "dim"}}"#)));
        app.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Light"));
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let (register_g, apply_g) = scenario_groups(
                &groups,
                groups_cursor,
                &dim,
                app_init,
                "system",
                "One Light",
            );
            let applied = assert_applied(&events_in_group(&events, events_cursor, apply_g.id));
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
        }
    });
}
