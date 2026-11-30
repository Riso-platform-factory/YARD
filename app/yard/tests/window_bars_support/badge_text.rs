use super::with_badge;
use crate::window_bars_support::Probe;
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, HeadlessAppContext,
    LineLayout, NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size,
    TextRenderingMode, px, size,
};
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use yard_app::Bars;

/// Records the exact string the actual badge submits to GPUI for text layout.
#[derive(Default)]
struct TextRecorder {
    lines: Mutex<Vec<String>>,
}

impl PlatformTextSystem for TextRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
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
        self.lines.lock().unwrap().push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

#[test]
fn badge_text_shows_exact_counts_up_to_99_and_caps_larger_counts() {
    let mut actual = Vec::new();
    for count in [3, 42, 99, 100, 123] {
        // Fresh text system for each count so a cached string cannot hide it.
        let text = Arc::new(TextRecorder::default());
        let mut cx = HeadlessAppContext::new(text.clone());
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = yard_shell::Extension::new(cx, "probe").unwrap();
            with_badge(cx, &ext);
            cx.global::<Probe>()
                .0
                .clone()
                .set_view_badge(cx, "explorer", Some(count));
        });
        let window = cx
            .open_window(size(px(1200.), px(900.)), yard_shell::new_shell)
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let lines = text.lines.lock().unwrap();
        let badge: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
            .cloned()
            .collect();
        actual.push((count, badge));
    }
    assert_eq!(
        actual,
        [
            (3, vec!["3".to_owned()]),
            (42, vec!["42".to_owned()]),
            (99, vec!["99".to_owned()]),
            (100, vec!["99+".to_owned()]),
            (123, vec!["99+".to_owned()])
        ]
    );
}
