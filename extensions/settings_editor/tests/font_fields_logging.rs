yard_log_capture::install_before_main!();

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Modifiers, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TestAppContext, TestDispatcher,
    TextRenderingMode, VisualTestContext, WindowOptions, px, size,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use yard_shell::Extension;

#[derive(Clone)]
struct FixedFonts(Vec<String>);

impl PlatformTextSystem for FixedFonts {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.0.clone()
    }
    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(descriptor)
    }
    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }
    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }
    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }
    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> gpui::LineLayout {
        NoopTextSystem.layout_line(text, font_size, runs)
    }
    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "settings-editor-font-logging-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[gpui::test]
fn choosing_font_logs_settings_editor_change_without_font_name() {
    let temp = TempDir::new();
    let settings = temp.0.join("settings.json");
    fs::write(&settings, "{}").unwrap();
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(FixedFonts(vec![
            "IBM Plex Sans".into(),
            "Lilex".into(),
            "SecretFontName".into(),
        ])),
    );
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.clone());
        yard_settings::watch(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);
    });
    let open_task = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open_task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot.borrow_mut().take().unwrap().unwrap();
    cx.simulate_window_resize(window.into(), size(px(1100.), px(900.)));
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.dispatch_action(settings_editor::Open);
    let settle = |v: &mut VisualTestContext| {
        v.run_until_parked();
        for _ in 0..3 {
            v.update(|w, _| w.refresh());
            v.run_until_parked();
        }
    };
    settle(&mut visual);
    let nav = visual.debug_bounds("settings-nav:appearance").unwrap();
    visual.simulate_click(nav.center(), Modifiers::default());
    settle(&mut visual);

    let (groups, lines) = yard_log_capture::capture_logs(|trace| {
        let trigger = visual.debug_bounds("field:theme.code_font_family").unwrap();
        visual.simulate_click(trigger.center(), Modifiers::default());
        settle(&mut visual);
        visual.simulate_input("Secret");
        settle(&mut visual);
        visual.simulate_keystrokes("enter");
        settle(&mut visual);

        let groups = trace.groups();
        let lines = trace.lines();
        for g in groups
            .iter()
            .filter(|g| g.name == "settings-editor-change" || g.name == "popover-open")
        {
            for v in g.fields.values() {
                assert!(
                    !v.contains("SecretFontName") && !v.to_lowercase().contains("secret"),
                    "change/popover group leaked query or option text: {g:#?}"
                );
            }
        }
        for line in &lines {
            if line.target.starts_with("settings_editor")
                || line.target.starts_with("yard_ui::picker")
                || line.target.starts_with("yard_ui::popover")
            {
                assert!(
                    !line.message.to_lowercase().contains("secret")
                        && line
                            .fields
                            .values()
                            .all(|v| !v.to_lowercase().contains("secret")),
                    "dropdown/editor line leaked query or option text: {line:#?}"
                );
            }
        }
        (groups, lines)
    });

    assert!(
        groups.iter().any(|g| {
            g.name == "settings-editor-change"
                && g.fields.get("section").map(|v| v.trim_matches('"')) == Some("theme")
                && g.fields.get("field").map(|v| v.trim_matches('"')) == Some("code_font_family")
        }),
        "choosing a font must open settings-editor-change{{section=theme, field=code_font_family}}: {groups:#?}"
    );
    assert!(
        lines
            .iter()
            .all(|l| !matches!(l.level, tracing::Level::ERROR | tracing::Level::WARN)),
        "unexpected ERROR/WARN trace lines: {lines:#?}"
    );
}
