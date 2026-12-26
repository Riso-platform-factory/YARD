use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, ShapedRun, Size, TextRenderingMode,
};
use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const BROKEN_GLYPH: GlyphId = GlyphId(41);

pub enum TestTextSystem {
    // GPUI's default headless shaper reports increasing byte indices even
    // for Hebrew. Model a pure RTL run in visual order with decreasing offsets.
    BackwardHebrew,
    AlternatingFallback,
    SplitEmojiGlyphs,
    RecordShaping(Arc<Mutex<Vec<String>>>),
    BrokenRasterizer {
        private_error: &'static str,
        attempts: AtomicUsize,
    },
}

impl PlatformTextSystem for TestTextSystem {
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

    fn glyph_for_char(&self, font: FontId, character: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, character)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        if let Self::BrokenRasterizer {
            private_error,
            attempts,
        } = self
            && params.glyph_id == BROKEN_GLYPH
        {
            attempts.fetch_add(1, Ordering::Relaxed);
            return Err(std::io::Error::other(*private_error).into());
        }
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
        if let Self::RecordShaping(lines) = self {
            lines.lock().unwrap().push(text.to_owned());
        }
        let mut line = NoopTextSystem.layout_line(text, font_size, runs);
        if matches!(self, Self::BackwardHebrew)
            && !text.is_empty()
            && text
                .chars()
                .all(|ch| ('\u{05d0}'..='\u{05ea}').contains(&ch))
        {
            let mut indices = text.char_indices().rev().map(|(offset, _)| offset);
            for run in &mut line.runs {
                let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
                for (glyph, offset) in glyphs.iter_mut().zip(&mut indices) {
                    glyph.index = offset;
                }
                run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
            }
        }
        if matches!(self, Self::BrokenRasterizer { .. }) && text == "x" {
            let mut glyphs = std::mem::take(&mut line.runs[0].glyphs).into_vec();
            glyphs[0].id = BROKEN_GLYPH;
            line.runs[0].glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        if (matches!(self, Self::AlternatingFallback) && text.starts_with("a界"))
            || (matches!(self, Self::SplitEmojiGlyphs) && text == "a👩‍💻b")
        {
            // Keep the visual positions but return one run per glyph, as
            // when adjacent glyphs switch primary and fallback fonts.
            line.runs = std::mem::take(&mut line.runs)
                .into_iter()
                .flat_map(|run| run.glyphs.into_vec())
                .enumerate()
                .map(|(index, glyph)| ShapedRun {
                    font_id: FontId(if matches!(self, Self::SplitEmojiGlyphs) {
                        index % 2
                    } else {
                        usize::from(!text.as_bytes()[glyph.index].is_ascii())
                    }),
                    glyphs: gpui::ShapedGlyphs::from_vec(vec![glyph]),
                })
                .collect();
        }
        line
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}
