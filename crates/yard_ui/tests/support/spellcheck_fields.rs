//! Shared helpers for the `yard_ui` field spellcheck tests (#78 part B).
//!
//! # Assumed API and seams for part B
//!
//! Public field API (gated behind `#[cfg(feature = "dev")]` until promotion):
//! - On `yard_ui::TextInput`:
//!   - `pub fn spellcheck(mut self, option: Spellcheck) -> Self`
//!   - `pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>)`
//!   - `pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus`
//! - On `yard_ui::TextArea`:
//!   - `pub fn spellcheck(mut self, option: Spellcheck) -> Self`
//!   - `pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>)`
//!   - `pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus`
//! - On `yard_ui::TextField`:
//!   - `pub fn spellcheck(mut self, option: Spellcheck) -> Self`
//!   - `pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>)`
//!   - `pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus`
//!
//! Hidden backend inspection seam (in `yard_ui`, mirroring `yard_shell::global_shortcuts_backend`):
//! - `#[doc(hidden)] pub fn spellcheck_backend(cx: &App) -> Option<&SpellcheckBackend>`
//!
//! Startup & test-harness seams (tested in `yard_app/tests/spellcheck_startup.rs` and
//! `yard_test/tests/spellcheck.rs`):
//! - `yard_app::init_with_backends` installs `SpellcheckBackend::system()` (after calling
//!   `yard_ui::init_spellcheck()` on the main thread) on ordinary launches, `SpellcheckBackend::memory()`
//!   in test contexts, preserves a pre-installed backend, and sets `paths.data_dir()` via
//!   `yard_ui::set_spellcheck_data_dir` before extensions run.
//! - `yard_test::TestApp` installs `SpellcheckBackend::memory()` before `yard_app::init_with_backends`
//!   and exposes `pub fn spellcheck_backend(&self) -> &SpellcheckBackend` (with `yard_ui` added to
//!   `crates/yard_test/Cargo.toml` dependencies and `dev` feature).

use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun,
    GlyphId, Hsla, InteractiveElement as _, IntoElement, LineLayout, NoopTextSystem, PaddedBool32,
    ParentElement, Pixels, PlatformTextSystem, Render, RenderGlyphParams, Result as GpuiResult,
    ScaledPixels, SharedString, Size, Styled, TestAppContext, TextRenderingMode, VisualTestContext,
    Window, div, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    fs,
    ops::Range,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use theme::ActiveTheme as _;
use yard_settings::WriteOutcome;
use yard_ui::{
    PendingSpellcheckCheck, SPELLCHECK_DELAY, Spellcheck, SpellcheckBackend, SpellcheckOp,
    SpellcheckStatus, SpellcheckUnavailable, bind_text_area_keys, bind_text_input_keys,
    set_spellcheck_backend, set_spellcheck_data_dir, v_flex,
};

pub const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedUnderline {
    pub bounds: Bounds<Pixels>,
    pub content_mask: Bounds<Pixels>,
    pub color: Hsla,
    pub thickness: Pixels,
    pub wavy: bool,
}

impl PaintedUnderline {
    pub fn visible_bounds(&self) -> Bounds<Pixels> {
        self.bounds.intersect(&self.content_mask)
    }
}

pub fn painted_underlines(view: &mut VisualTestContext) -> Vec<PaintedUnderline> {
    view.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: ScaledPixels| px(value.as_f32() / scale);
        let to_bounds = |bounds: Bounds<ScaledPixels>| {
            Bounds::new(bounds.origin.map(to_px), bounds.size.map(to_px))
        };
        let wavy_true = PaddedBool32::from(true);
        window
            .painted_underlines()
            .into_iter()
            .map(|underline| PaintedUnderline {
                bounds: to_bounds(underline.bounds),
                content_mask: to_bounds(underline.content_mask.bounds),
                color: underline.color,
                thickness: to_px(underline.thickness),
                wavy: underline.wavy == wavy_true,
            })
            .collect()
    })
}

pub fn wavy_underlines(view: &mut VisualTestContext) -> Vec<PaintedUnderline> {
    painted_underlines(view)
        .into_iter()
        .filter(|underline| underline.wavy)
        .collect()
}

pub fn straight_underlines(view: &mut VisualTestContext) -> Vec<PaintedUnderline> {
    painted_underlines(view)
        .into_iter()
        .filter(|underline| !underline.wavy)
        .collect()
}

pub fn warning_color(view: &mut VisualTestContext) -> Hsla {
    view.update(|_, cx| cx.theme().status().warning)
}

pub fn editor_foreground(view: &mut VisualTestContext) -> Hsla {
    view.update(|_, cx| cx.theme().colors().editor_foreground)
}

pub fn assert_wavy_matches_bounds(
    underline: &PaintedUnderline,
    expected: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    warning: Hsla,
    label: &str,
) {
    assert!(underline.wavy, "{label}: expected a wavy underline");
    assert_eq!(
        underline.color, warning,
        "{label}: wavy underline must use the theme's warning color"
    );
    assert!(
        underline.thickness > px(0.),
        "{label}: wavy underline must have positive thickness"
    );
    let tolerance = px(2.);
    assert!(
        (underline.bounds.left() - expected.left()).abs() <= tolerance,
        "{label}: underline left {:?} should match word left {:?} (underline={underline:?}, expected={expected:?})",
        underline.bounds.left(),
        expected.left()
    );
    assert!(
        (underline.bounds.right() - expected.right()).abs() <= tolerance,
        "{label}: underline right {:?} should match word right {:?} (underline={underline:?}, expected={expected:?})",
        underline.bounds.right(),
        expected.right()
    );
    assert!(
        underline.bounds.top() >= expected.top() - px(1.)
            && underline.bounds.bottom() <= expected.bottom() + px(3.),
        "{label}: underline vertical band {:?}..{:?} should sit under the word row {:?}..{:?}",
        underline.bounds.top(),
        underline.bounds.bottom(),
        expected.top(),
        expected.bottom()
    );
    let padded_clip = clip.dilate(px(1.5));
    assert!(
        underline.content_mask.left() >= padded_clip.left()
            && underline.content_mask.right() <= padded_clip.right()
            && underline.content_mask.top() >= padded_clip.top()
            && underline.content_mask.bottom() <= padded_clip.bottom(),
        "{label}: underline content mask {:?} must be clipped within viewport {:?}",
        underline.content_mask,
        clip
    );
}

pub fn memory(languages: &[&str]) -> SpellcheckBackend {
    let backend = SpellcheckBackend::memory();
    backend.set_languages(languages);
    backend
}

pub fn language(tag: &str) -> Spellcheck {
    Spellcheck::Language(SharedString::from(tag.to_owned()))
}

pub fn available(tag: &str) -> SpellcheckStatus {
    SpellcheckStatus::Available {
        language: SharedString::from(tag.to_owned()),
    }
}

pub fn unavailable(reason: SpellcheckUnavailable) -> SpellcheckStatus {
    SpellcheckStatus::Unavailable { reason }
}

pub fn utf16_range(text: &str, bytes: Range<usize>) -> Range<usize> {
    let start = text[..bytes.start].encode_utf16().count();
    start..start + text[bytes].encode_utf16().count()
}

pub fn word_byte_range(text: &str, needle: &str) -> Range<usize> {
    let start = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle:?} in {text:?}"));
    start..start + needle.len()
}

pub fn checks(backend: &SpellcheckBackend) -> Vec<(String, String)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Check { language, text, .. } => Some((language, text)),
            _ => None,
        })
        .collect()
}

pub fn discovers(backend: &SpellcheckBackend) -> usize {
    backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::Discover))
        .count()
}

pub fn check_texts(backend: &SpellcheckBackend) -> Vec<String> {
    checks(backend).into_iter().map(|(_, text)| text).collect()
}

pub fn no_system_dictionary_call(backend: &SpellcheckBackend) {
    let touched: Vec<_> = backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::SystemDictionary))
        .collect();
    assert!(
        touched.is_empty(),
        "the system's dictionary must never be touched: {touched:?}"
    );
}

/// Initializes settings, i18n, UI, key bindings, and the memory spellcheck backend.
pub fn setup_env(
    cx: &mut TestAppContext,
    backend: &SpellcheckBackend,
    theme_mode: Option<&str>,
) -> TempDir {
    cx.executor().allow_parking();
    let data = TempDir::new().expect("create temp spellcheck test dir");
    let settings_path = data.path().join("settings.json");
    let initial = theme_mode.map_or_else(|| json!({}), |mode| json!({ "theme": { "mode": mode } }));
    fs::write(&settings_path, format!("{initial}\n")).expect("write settings");
    let data_dir = data.path().to_path_buf();
    let backend = backend.clone();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        for locale in ["en", "vi", "fr"] {
            yard_i18n::register(cx, "spellcheck_field_test", locale, r#"{"k": "v"}"#).unwrap();
        }
        yard_ui::init(cx);
        if theme_mode.is_some() {
            yard_ui::apply_theme_setting(cx);
        }
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        set_spellcheck_data_dir(cx, data_dir);
        set_spellcheck_backend(cx, backend);
    });
    set_app_locale_in_cx(cx, "en");
    data
}

pub fn set_app_locale_in_cx(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

pub fn set_app_locale(view: &mut VisualTestContext, tag: &str) {
    let task =
        view.update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    view.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    view.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
    draw_frame(view);
    view.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

pub fn draw_frame(view: &mut VisualTestContext) {
    view.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    view.run_until_parked();
}

pub fn wait_until_visual(
    view: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        draw_frame(view);
        if done(view) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

pub fn settle_visual(view: &mut VisualTestContext) {
    for _ in 0..20 {
        view.run_until_parked();
        thread::sleep(Duration::from_millis(3));
    }
    draw_frame(view);
}

pub fn advance_for_check(view: &mut VisualTestContext) {
    draw_frame(view);
    view.executor().advance_clock(SPELLCHECK_DELAY);
    draw_frame(view);
}

pub fn wait_for_checks_visual(
    view: &mut VisualTestContext,
    backend: &SpellcheckBackend,
    count: usize,
) {
    wait_until_visual(view, &format!("{count} backend check(s)"), |_| {
        checks(backend).len() >= count
    });
    assert_eq!(
        checks(backend).len(),
        count,
        "backend ran more checks than expected: {:?}",
        checks(backend)
    );
}

pub fn take_pending_visual(
    view: &mut VisualTestContext,
    backend: &SpellcheckBackend,
) -> PendingSpellcheckCheck {
    let mut pending = None;
    wait_until_visual(view, "a held manual check", |_| {
        pending = backend.take_pending_check();
        pending.is_some()
    });
    pending.unwrap()
}

pub struct Host<E> {
    pub editor: Entity<E>,
    pub width: Pixels,
}

impl<E: Render> Render for Host<E> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            div()
                .debug_selector(|| "spellcheck-editor".into())
                .w(self.width)
                .child(self.editor.clone()),
        )
    }
}

pub struct FieldHarness<E> {
    pub view: VisualTestContext,
    pub entity: Entity<E>,
    pub backend: SpellcheckBackend,
    pub _data: TempDir,
}

impl<E: Render> FieldHarness<E> {
    pub fn open(
        cx: &mut TestAppContext,
        backend: SpellcheckBackend,
        width: f32,
        theme_mode: Option<&str>,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        let data = setup_env(cx, &backend, theme_mode);
        let window = cx.open_window(size(px(640.), px(480.)), |window, cx| Host {
            editor: cx.new(|cx| build(window, cx)),
            width: px(width),
        });
        let entity = window
            .read_with(cx, |host, _| host.editor.clone())
            .expect("host root");
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.update(|window, _| window.activate_window());
        draw_frame(&mut view);
        Self {
            view,
            entity,
            backend,
            _data: data,
        }
    }

    pub fn draw(&mut self) {
        draw_frame(&mut self.view);
    }

    pub fn editor_bounds(&mut self) -> Bounds<Pixels> {
        self.view
            .debug_bounds("spellcheck-editor")
            .expect("spellcheck-editor bounds")
    }

    pub fn update<T>(&mut self, f: impl FnOnce(&mut E, &mut Window, &mut Context<E>) -> T) -> T {
        self.view
            .update(|window, cx| self.entity.update(cx, |editor, cx| f(editor, window, cx)))
    }
}

type RecordedShape = (String, Vec<usize>);

/// Records every `layout_line` call's text and run lengths so tests can prove
/// spellcheck neither splits `TextRun`s nor reshapes lines when marks arrive.
#[derive(Clone, Default)]
pub struct RecordingTextSystem {
    calls: Arc<Mutex<Vec<RecordedShape>>>,
}

impl RecordingTextSystem {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }

    pub fn calls(&self) -> Vec<RecordedShape> {
        self.calls.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> GpuiResult<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> GpuiResult<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> GpuiResult<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> GpuiResult<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, character: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, character)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> GpuiResult<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> GpuiResult<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let lengths = runs.iter().map(|run| run.len).collect();
        self.calls.lock().unwrap().push((text.to_owned(), lengths));
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

/// Returns a platform text system that shapes mixed LTR/RTL text in true visual
/// order: CoreText (`AppleTextSystem`) on macOS, and a deterministic mixed-bidi
/// shaper wrapping `NoopTextSystem` on other platforms.
pub fn mixed_bidi_text_system() -> Arc<dyn PlatformTextSystem> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(gpui_platform_apple::AppleTextSystem::new())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(MixedBidiTextSystem)
    }
}

#[cfg(not(target_os = "macos"))]
struct MixedBidiTextSystem;

#[cfg(not(target_os = "macos"))]
impl PlatformTextSystem for MixedBidiTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> GpuiResult<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> GpuiResult<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> GpuiResult<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> GpuiResult<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, character: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, character)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> GpuiResult<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> GpuiResult<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut line = NoopTextSystem.layout_line(text, font_size, runs);
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let is_hebrew = |c: char| ('\u{0590}'..='\u{05FF}').contains(&c);
        let mut rtl_spans = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if is_hebrew(chars[i].1) {
                let start = i;
                let mut end = i + 1;
                let mut j = i + 1;
                while j < chars.len() && (is_hebrew(chars[j].1) || chars[j].1 == ' ') {
                    if is_hebrew(chars[j].1) {
                        end = j + 1;
                    }
                    j += 1;
                }
                rtl_spans.push(start..end);
                i = end;
            } else {
                i += 1;
            }
        }
        if !rtl_spans.is_empty() {
            let mut buffers: Vec<_> = line
                .runs
                .iter_mut()
                .map(|run| std::mem::take(&mut run.glyphs).into_vec())
                .collect();
            let mut glyphs: Vec<_> = buffers.iter_mut().flatten().collect();
            for span in rtl_spans {
                if span.end <= glyphs.len() {
                    let reversed: Vec<usize> =
                        span.clone().rev().map(|idx| glyphs[idx].index).collect();
                    for (slot, offset) in span.zip(reversed) {
                        glyphs[slot].index = offset;
                    }
                }
            }
            for (run, buffer) in line.runs.iter_mut().zip(buffers) {
                run.glyphs = gpui::ShapedGlyphs::from_vec(buffer);
            }
        }
        line
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

/// Independent glyph-based visual horizontal span `(left, right)` in line-local
/// pixels, derived directly from GPUI's `shape_line` glyphs in visual order
/// without calling any editor position or selection helpers.
pub fn glyph_word_x_span(view: &mut VisualTestContext, text: &str, word: &str) -> (Pixels, Pixels) {
    let range = word_byte_range(text, word);
    view.update(|window, cx| {
        let font = yard_ui::ui_font(cx);
        let font_size = yard_ui::ui_font_size(cx) * 0.875;
        let color = cx.theme().colors().editor_foreground;
        let run = gpui::TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::new(text), font_size, &[run], None);
        let mut glyphs: Vec<(usize, Pixels)> = shaped
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| (glyph.index, glyph.position.x))
            .collect();
        glyphs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        let mut xs: Vec<Pixels> = glyphs.iter().map(|(_, x)| *x).collect();
        xs.dedup();
        let next_x = |x: Pixels| -> Pixels {
            xs.iter()
                .copied()
                .find(|candidate| *candidate > x)
                .unwrap_or(shaped.width)
        };
        let mut left: Option<Pixels> = None;
        let mut right: Option<Pixels> = None;
        for (byte_index, x) in glyphs {
            if range.contains(&byte_index) {
                let glyph_right = next_x(x);
                left = Some(left.map_or(x, |cur| cur.min(x)));
                right = Some(right.map_or(glyph_right, |cur| cur.max(glyph_right)));
            }
        }
        (
            left.unwrap_or_else(|| panic!("no shaped glyphs for {word:?} in {text:?}")),
            right.unwrap_or_else(|| panic!("no shaped glyphs for {word:?} in {text:?}")),
        )
    })
}
