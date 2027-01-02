use gpui::TestAppContext;
use std::{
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
            "yard-code-font-log-{}-{}-{nanos:x}",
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

#[derive(Clone)]
struct FakeTextSystem(Vec<String>);

impl FakeTextSystem {
    fn new(installed: &[&str]) -> Self {
        Self(installed.iter().map(|s| (*s).to_owned()).collect())
    }
}

impl gpui::PlatformTextSystem for FakeTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        gpui::NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.0.clone()
    }

    fn font_id(&self, descriptor: &gpui::Font) -> gpui::Result<gpui::FontId> {
        gpui::NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        gpui::NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Size<f32>> {
        gpui::NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        gpui::NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> gpui::Result<gpui::Bounds<gpui::DevicePixels>> {
        gpui::NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        raster_bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        gpui::NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: gpui::Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        gpui::NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        font_size: gpui::Pixels,
    ) -> gpui::TextRenderingMode {
        gpui::NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

fn watched(target: &str) -> bool {
    let crate_name = target.split("::").next().unwrap_or(target);
    !target.starts_with("yard_ui::colors") && matches!(crate_name, "yard_ui" | "yard_settings")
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

fn fonts_app(cx: &TestAppContext) -> TestAppContext {
    TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(FakeTextSystem::new(&["IBM Plex Sans", "Lilex", "Menlo"])),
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

fn only_since<'a>(groups: &'a [TraceGroup], cursor: usize, name: &str) -> &'a TraceGroup {
    let mut found = groups[cursor..].iter().filter(|g| g.name == name);
    let Some(group) = found.next() else {
        panic!("no {name} group in {:#?}", &groups[cursor..]);
    };
    assert!(
        found.next().is_none(),
        "more than one {name} group in {:#?}",
        &groups[cursor..]
    );
    group
}

fn none_since(groups: &[TraceGroup], cursor: usize, name: &str) {
    let found: Vec<_> = groups[cursor..].iter().filter(|g| g.name == name).collect();
    assert!(found.is_empty(), "expected no {name} group, got {found:#?}");
}

fn assert_code_apply(group: &TraceGroup, parent: Option<u64>, family: &str) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert!(group.entered, "code-font-apply must be entered");
    assert_eq!(group.parent, parent);
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-apply fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["family"]), family);
}

fn assert_ui_apply_fallbacks(group: &TraceGroup, expected: &str) {
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["fallbacks", "family", "size"],
        "unexpected ui-font-apply fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["fallbacks"]), expected);
}

fn assert_code_check(group: &TraceGroup, family: &str) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert!(group.entered, "code-font-check must be entered");
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["family"],
        "unexpected code-font-check fields: {:#?}",
        group.fields
    );
    assert_eq!(text(&group.fields["family"]), family);
}

fn assert_only_event(events: &[TraceLine], cursor: usize, group: u64, message: &str) {
    let matched: Vec<_> = events[cursor..]
        .iter()
        .filter(|e| e.group == Some(group))
        .collect();
    assert_eq!(
        matched.len(),
        1,
        "expected `{message}` alone in group {group}, got {matched:#?}"
    );
    assert_eq!(matched[0].level, tracing::Level::DEBUG);
    assert_eq!(matched[0].message, message);
    assert!(
        matched[0].fields.is_empty(),
        "unexpected {message} fields: {:#?}",
        matched[0].fields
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

#[gpui::test]
fn code_font_and_fallbacks_log_every_contract_group_field_and_warning(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        let mut g_cur = 0;
        let mut e_cur = 0;
        let mut d_cur = 0;

        // 1. Default startup: Lilex, fallbacks=0, no check, no warnings.
        let path = temp.path().join("default.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| startup(cx, &path, None));
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let ui_g = only_since(&groups, g_cur, "ui-font-apply");
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_eq!(ui_g.parent, Some(app_init));
            assert_ui_apply_fallbacks(ui_g, "0");
            assert_code_apply(code_g, ui_g.parent, "Lilex");
            assert_only_event(&events, e_cur, ui_g.id, "applied");
            assert_only_event(&events, e_cur, code_g.id, "applied");
            none_since(&groups, g_cur, "ui-font-check");
            none_since(&groups, g_cur, "code-font-check");
            diagnostics_since(&diagnostics, d_cur, 0);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 2. Explicit Lilex and .SystemUIFont never open code-font-check.
        for (file, family) in [("explicit.json", "Lilex"), ("system.json", ".SystemUIFont")] {
            let path = temp.path().join(file);
            let app = fonts_app(cx);
            let content = format!(r#"{{"theme": {{"code_font_family": "{family}"}}}}"#);
            let app_init = app.update(|cx| startup(cx, &path, Some(&content)));
            app.run_until_parked();
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_code_apply(code_g, Some(app_init), family);
            assert_only_event(&events, e_cur, code_g.id, "applied");
            none_since(&groups, g_cur, "code-font-check");
            diagnostics_since(&diagnostics, d_cur, 0);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 3. Installed code font checks in code-font-check with `installed`.
        let path = temp.path().join("menlo.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| {
            startup(
                cx,
                &path,
                Some(r#"{"theme": {"code_font_family": "Menlo"}}"#),
            )
        });
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_code_apply(code_g, Some(app_init), "Menlo");
            assert_only_event(&events, e_cur, code_g.id, "applied");
            let check_g = only_since(&groups, g_cur, "code-font-check");
            assert_code_check(check_g, "Menlo");
            assert_only_event(&events, e_cur, check_g.id, "installed");
            diagnostics_since(&diagnostics, d_cur, 0);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 4. Missing code font warns once inside code-font-check; unrelated change logs unchanged and stays silent.
        let path = temp.path().join("missing-code.json");
        let app = fonts_app(cx);
        let app_init = app.update(|cx| {
            startup(
                cx,
                &path,
                Some(r#"{"theme": {"code_font_family": "Nope Mono"}}"#),
            )
        });
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_code_apply(code_g, Some(app_init), "Nope Mono");
            assert_only_event(&events, e_cur, code_g.id, "applied");
            let check_g = only_since(&groups, g_cur, "code-font-check");
            assert_code_check(check_g, "Nope Mono");
            assert_only_event(&events, e_cur, check_g.id, "missing");
            let warn = &diagnostics_since(&diagnostics, d_cur, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(check_g.id));
            assert_eq!(warn.message, "font Nope Mono is not installed");
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }
        fs::write(
            &path,
            r#"{"theme": {"code_font_family": "Nope Mono", "mode": "dark"}}"#,
        )
        .unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_eq!(text(&code_g.fields["family"]), "Nope Mono");
            assert_only_event(&events, e_cur, code_g.id, "unchanged");
            none_since(&groups, g_cur, "code-font-check");
            diagnostics_since(&diagnostics, d_cur, 0);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 5. Changing font_fallbacks updates the count field on ui-font-apply and starts no check.
        fs::write(
            &path,
            r#"{"theme": {"code_font_family": "Nope Mono", "mode": "dark", "font_fallbacks": ["Noto Sans", "Unknown"]}}"#,
        )
        .unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let ui_g = only_since(&groups, g_cur, "ui-font-apply");
            let code_g = only_since(&groups, g_cur, "code-font-apply");
            assert_ui_apply_fallbacks(ui_g, "2");
            assert_only_event(&events, e_cur, ui_g.id, "applied");
            assert_only_event(&events, e_cur, code_g.id, "applied");
            none_since(&groups, g_cur, "ui-font-check");
            none_since(&groups, g_cur, "code-font-check");
            diagnostics_since(&diagnostics, d_cur, 0);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 6. Both UI and code fonts missing at startup log separate checks and separate WARNs.
        let path = temp.path().join("both-missing.json");
        let app = fonts_app(cx);
        app.update(|cx| {
            startup(
                cx,
                &path,
                Some(r#"{"theme": {"ui_font_family": "Nope Sans", "code_font_family": "Nope Mono"}}"#),
            )
        });
        app.run_until_parked();
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let ui_check = only_since(&groups, g_cur, "ui-font-check");
            let code_check = only_since(&groups, g_cur, "code-font-check");
            assert_eq!(text(&ui_check.fields["family"]), "Nope Sans");
            assert_code_check(code_check, "Nope Mono");
            assert_only_event(&events, e_cur, ui_check.id, "missing");
            assert_only_event(&events, e_cur, code_check.id, "missing");
            let warns = diagnostics_since(&diagnostics, d_cur, 2);
            assert!(warns.iter().any(|w| {
                w.level == log::Level::Warn
                    && w.group == Some(ui_check.id)
                    && w.message == "font Nope Sans is not installed"
            }));
            assert!(warns.iter().any(|w| {
                w.level == log::Level::Warn
                    && w.group == Some(code_check.id)
                    && w.message == "font Nope Mono is not installed"
            }));
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diagnostics.len();
        }

        // 7. Two windows do not check or warn a second time for the code font.
        let path = temp.path().join("two-windows.json");
        let mut app = fonts_app(cx);
        app.update(|cx| {
            startup(
                cx,
                &path,
                Some(r#"{"theme": {"code_font_family": "Nope Mono"}}"#),
            )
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
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let check_g = only_since(&groups, g_cur, "code-font-check");
            assert_code_check(check_g, "Nope Mono");
            assert_only_event(&events, e_cur, check_g.id, "missing");
            let warn = &diagnostics_since(&diagnostics, d_cur, 1)[0];
            assert_eq!(warn.level, log::Level::Warn);
            assert_eq!(warn.group, Some(check_g.id));
            assert_eq!(warn.message, "font Nope Mono is not installed");
        }
    });
}
