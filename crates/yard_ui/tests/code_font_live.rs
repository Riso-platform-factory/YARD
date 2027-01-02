use gpui::{
    AppContext, Bounds, Context, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun, GlyphId,
    IntoElement, LineLayout, NoopTextSystem, ParentElement, Pixels, PlatformTextSystem, Render,
    RenderGlyphParams, Result, Size, Styled, TestAppContext, TextRenderingMode, VisualTestContext,
    Window, px, size,
};
use std::{
    borrow::Cow,
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use yard_ui::{Markdown, RichText, v_flex};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-code-font-live-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug)]
struct RecordedRun {
    text: String,
    font: Font,
}

#[derive(Clone, Debug)]
struct RecordedLine {
    font_size: Pixels,
    runs: Vec<RecordedRun>,
}

#[derive(Clone)]
struct FontRecordingTextSystem {
    installed: Vec<String>,
    fonts: Arc<Mutex<Vec<Font>>>,
    lines: Arc<Mutex<Vec<RecordedLine>>>,
}

impl FontRecordingTextSystem {
    fn new(installed: &[&str]) -> Self {
        Self {
            installed: installed.iter().map(|s| (*s).to_owned()).collect(),
            fonts: Arc::new(Mutex::new(Vec::new())),
            lines: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<RecordedLine> {
        self.lines.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for FontRecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.installed.clone()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        let mut fonts = self.fonts.lock().unwrap();
        if let Some(index) = fonts.iter().position(|existing| existing == font) {
            return Ok(FontId(index + 1));
        }
        fonts.push(font.clone());
        Ok(FontId(fonts.len()))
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
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let layout = NoopTextSystem.layout_line(text, font_size, runs);
        let fonts = self.fonts.lock().unwrap();
        let mut offset = 0usize;
        let mut recorded_runs = Vec::with_capacity(runs.len());
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                let font = fonts
                    .get(run.font_id.0.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default();
                recorded_runs.push(RecordedRun {
                    text: text[offset..end].to_owned(),
                    font,
                });
            }
            offset = end;
        }
        drop(fonts);
        self.lines.lock().unwrap().push(RecordedLine {
            font_size,
            runs: recorded_runs,
        });
        layout
    }

    fn recommended_rendering_mode(&self, font_id: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, size)
    }
}

struct LiveHost {
    tag: &'static str,
    markdown: Entity<Markdown>,
}

impl Render for LiveHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tag = self.tag;
        v_flex()
            .size_full()
            .gap_3()
            .p_4()
            .child(
                RichText::new()
                    .id(format!("{tag}-rich-text"))
                    .text(format!("{tag}_rt_prose "))
                    .code(format!("{tag}_rt_code")),
            )
            .child(self.markdown.clone())
    }
}

fn find_run<'a>(lines: &'a [RecordedLine], needle: &str) -> (&'a RecordedLine, &'a RecordedRun) {
    for line in lines.iter().rev() {
        for run in line.runs.iter().rev() {
            if run.text.contains(needle) {
                return (line, run);
            }
        }
    }
    panic!("missing shaped run containing {needle:?} in {lines:#?}");
}

fn fallback_names(font: &Font) -> Option<Vec<&str>> {
    font.fallbacks
        .as_ref()
        .map(|list| list.fallback_list().iter().map(String::as_str).collect())
}

fn pump_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..8 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn tick_and_pump(app: &TestAppContext, win1: &mut VisualTestContext, win2: &mut VisualTestContext) {
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    pump_frames(win1);
    pump_frames(win2);
}

#[gpui::test]
fn rich_text_and_markdown_redraw_with_new_code_font_and_fallbacks_in_every_window(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings = temp.0.join("settings.json");
    fs::write(&settings, "{}").unwrap();
    let recorder = FontRecordingTextSystem::new(&["IBM Plex Sans", "Lilex", "Menlo"]);
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(recorder.clone()),
    );

    app.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.clone());
        yard_settings::watch(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::bind_rich_text_keys(cx);
    });

    let open_window = |app: &mut TestAppContext, tag: &'static str| {
        let window = app.open_window(size(px(800.), px(600.)), move |window, cx| {
            let markdown = cx.new(|cx| {
                Markdown::new(
                    format!("{tag}_md_prose `{tag}_md_inline`\n\n```rust\n{tag}_md_block\n```"),
                    window,
                    cx,
                )
                .label(format!("{tag} doc"))
            });
            LiveHost { tag, markdown }
        });
        let mut visual = VisualTestContext::from_window(window.into(), app);
        pump_frames(&mut visual);
        visual
    };

    let mut win1 = open_window(&mut app, "win1");
    let mut win2 = open_window(&mut app, "win2");
    let lines = recorder.snapshot();

    for tag in ["win1", "win2"] {
        for suffix in ["rt_code", "md_inline", "md_block"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(run.font.family, "Lilex", "{needle} starts in Lilex");
            assert_eq!(fallback_names(&run.font), None);
        }
        for suffix in ["rt_prose", "md_prose"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(run.font.family, "IBM Plex Sans");
            assert_eq!(fallback_names(&run.font), None);
        }
    }

    // Live change of code font family and fallbacks redraws both windows without window.refresh().
    recorder.clear();
    fs::write(
        &settings,
        r#"{"theme": {"code_font_family": "Menlo", "font_fallbacks": ["Noto Sans CJK SC", "Unknown Fallback"]}}"#,
    )
    .unwrap();
    tick_and_pump(&app, &mut win1, &mut win2);
    let expected_fallbacks = ["Noto Sans CJK SC", "Unknown Fallback"];
    let lines = recorder.snapshot();
    app.read(|cx| {
        assert_eq!(yard_ui::code_font(cx).family, "Menlo");
        assert_eq!(theme::theme_settings(cx).buffer_font(cx).family, "Menlo");
        assert_eq!(
            fallback_names(&yard_ui::code_font(cx)),
            Some(expected_fallbacks.to_vec())
        );
        assert_eq!(
            fallback_names(&yard_ui::ui_font(cx)),
            Some(expected_fallbacks.to_vec())
        );
    });
    for tag in ["win1", "win2"] {
        for suffix in ["rt_code", "md_inline", "md_block"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(
                run.font.family, "Menlo",
                "{needle} must redraw with the new code font"
            );
            assert_eq!(
                fallback_names(&run.font),
                Some(expected_fallbacks.to_vec()),
                "{needle} must carry fallbacks in order"
            );
        }
        for suffix in ["rt_prose", "md_prose"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(run.font.family, "IBM Plex Sans");
            assert_eq!(
                fallback_names(&run.font),
                Some(expected_fallbacks.to_vec()),
                "{needle} must carry fallbacks in order"
            );
        }
    }

    // Missing code font falls back to Lilex while preserving fallbacks in both windows.
    recorder.clear();
    fs::write(
        &settings,
        r#"{"theme": {"code_font_family": "Nope Mono", "font_fallbacks": ["Noto Sans CJK SC"]}}"#,
    )
    .unwrap();
    tick_and_pump(&app, &mut win1, &mut win2);
    let lines = recorder.snapshot();
    for tag in ["win1", "win2"] {
        for suffix in ["rt_code", "md_inline", "md_block"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(run.font.family, "Lilex", "{needle} falls back to Lilex");
            assert_eq!(
                fallback_names(&run.font),
                Some(vec!["Noto Sans CJK SC"]),
                "{needle} keeps fallbacks after code font fallback"
            );
        }
    }

    // Clearing fallbacks removes them from both UI and code runs.
    recorder.clear();
    fs::write(
        &settings,
        r#"{"theme": {"code_font_family": "Menlo", "font_fallbacks": []}}"#,
    )
    .unwrap();
    tick_and_pump(&app, &mut win1, &mut win2);
    let lines = recorder.snapshot();
    for tag in ["win1", "win2"] {
        for suffix in ["rt_code", "md_inline", "md_block"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(fallback_names(&run.font), None);
        }
        for suffix in ["rt_prose", "md_prose"] {
            let needle = format!("{tag}_{suffix}");
            let (_, run) = find_run(&lines, &needle);
            assert_eq!(fallback_names(&run.font), None);
        }
    }
}

#[gpui::test]
fn inline_code_keeps_surrounding_text_size_while_buffer_font_size_follows_ui_size(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings = temp.0.join("settings.json");
    fs::write(&settings, r#"{"theme": {"ui_font_size": 20}}"#).unwrap();
    let recorder = FontRecordingTextSystem::new(&["IBM Plex Sans", "Lilex"]);
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(recorder.clone()),
    );

    app.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::bind_rich_text_keys(cx);
    });

    let window = app.open_window(size(px(800.), px(600.)), |window, cx| {
        let markdown = cx.new(|cx| Markdown::new("md_prose `md_inline`", window, cx).label("doc"));
        LiveHost {
            tag: "sz",
            markdown,
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.update(|window, cx| {
        window.set_rem_size(yard_ui::ui_font_size(cx));
    });
    pump_frames(&mut visual);

    app.read(|cx| {
        assert_eq!(yard_ui::ui_font_size(cx), px(20.));
        assert_eq!(
            theme::theme_settings(cx).buffer_font_size(cx),
            px(20. * 15. / 16.)
        );
    });

    let lines = recorder.snapshot();
    let (rt_prose_line, _) = find_run(&lines, "sz_rt_prose");
    let (rt_code_line, _) = find_run(&lines, "sz_rt_code");
    assert_eq!(
        rt_code_line.font_size, rt_prose_line.font_size,
        "inline code in RichText keeps surrounding text size"
    );
    let (md_prose_line, _) = find_run(&lines, "md_prose");
    let (md_code_line, _) = find_run(&lines, "md_inline");
    assert_eq!(
        md_code_line.font_size, md_prose_line.font_size,
        "inline code in Markdown keeps surrounding text size"
    );
}
