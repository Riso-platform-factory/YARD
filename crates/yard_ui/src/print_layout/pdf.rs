use std::collections::HashMap;

use krilla::{
    Document, SerializeSettings,
    color::luma,
    geom::{PathBuilder, Point, Rect},
    paint::Fill,
    surface::Surface,
    tagging::{ContentTag, SpanTag},
    text::{Font, Glyph, GlyphId},
};
use rustybuzz::ttf_parser;

use super::{
    BASELINE_PT, BODY_PT, LINE_PT, Page, PageRun, Pages, Refused, ShapedGlyph, font_aliases,
    shaping::Face,
};

const INK: u8 = 26;
const CODE_BACKGROUND: u8 = 242;

#[derive(Clone, Debug, Default)]
pub(super) struct FontEncoding {
    count: u16,
    aliases: Vec<GlyphId>,
    mappings: HashMap<GlyphId, Vec<(String, GlyphId)>>,
}

pub(super) fn font_encodings(pages: &[Page]) -> Result<[FontEncoding; Face::FONTS.len()], Refused> {
    let mut encodings: [FontEncoding; Face::FONTS.len()] = Default::default();
    for (encoding, bytes) in encodings.iter_mut().zip(Face::FONTS) {
        encoding.count = bundled_face(bytes).number_of_glyphs();
    }
    for page in pages {
        for run in page
            .lines
            .iter()
            .flat_map(|line| &line.runs)
            .chain(&page.footer)
        {
            let encoding = &mut encodings[run.face.index()];
            for shaped in &run.glyphs {
                let glyph = &shaped.glyph;
                encoding.record(glyph.glyph_id(), &run.text[glyph.text_range()])?;
            }
        }
    }
    Ok(encodings)
}

fn bundled_face(bytes: &[u8]) -> ttf_parser::Face<'_> {
    ttf_parser::Face::parse(bytes, 0).expect("bundled print font must be readable")
}

impl FontEncoding {
    fn record(&mut self, id: GlyphId, text: &str) -> Result<(), Refused> {
        let mappings = self.mappings.entry(id).or_default();
        if mappings.iter().any(|(encoded, _)| encoded == text) {
            return Ok(());
        }
        // Krilla 0.8 uses one CID and one ToUnicode entry per glyph ID.
        // Keep a second ID when the same outline stands for different text.
        let encoded = if mappings.is_empty() {
            id
        } else {
            let alias = GlyphId::new(u32::from(self.count));
            self.count = self.count.checked_add(1).ok_or(Refused::UnsupportedGlyph)?;
            self.aliases.push(id);
            alias
        };
        mappings.push((text.to_owned(), encoded));
        Ok(())
    }

    fn font(&self, face: Face) -> Font {
        let bytes = face.bytes();
        let data = if self.aliases.is_empty() {
            bytes.into()
        } else {
            font_aliases::with_aliases(&bundled_face(bytes), &self.aliases).into()
        };
        Font::new(data, 0).expect("bundled print font must be embeddable")
    }

    fn id(&self, id: GlyphId, text: &str) -> GlyphId {
        self.mappings[&id]
            .iter()
            .find_map(|(encoded, glyph)| (encoded == text).then_some(*glyph))
            .expect("every laid out glyph has a PDF encoding")
    }
}

/// Encodes laid-out pages as a selectable PDF.
pub fn write_pdf(pages: &Pages) -> Vec<u8> {
    let _span = tracing::trace_span!("pdf-encode", page_count = pages.page_count()).entered();
    let mut document = Document::new_with(SerializeSettings {
        xmp_metadata: false,
        ..Default::default()
    });
    let mut fonts: [Option<Font>; Face::FONTS.len()] = Default::default();
    for page in pages.pages() {
        let mut output = document.start_page_with(pages.settings.clone());
        let mut surface = output.surface();

        for line in page.lines() {
            let y = line.baseline_y_pt();
            let mut x = page.margin_pt();
            // Backgrounds must be behind all ink, even when glyphs overhang.
            for run in line.runs() {
                if run.code() {
                    fill_rect(
                        &mut surface,
                        CODE_BACKGROUND,
                        x,
                        y - BASELINE_PT,
                        run.width,
                        LINE_PT,
                    );
                }
                x += run.width;
            }

            x = page.margin_pt();
            for runs in line
                .runs()
                .chunk_by(|a, b| a.face.index() == b.face.index())
            {
                let face = runs[0].face;
                let encoding = &pages.encodings[face.index()];
                let font = fonts[face.index()].get_or_insert_with(|| encoding.font(face));
                draw_text(&mut surface, font, encoding, x, y, runs);
                for run in runs {
                    if run.underlined() {
                        fill_rect(&mut surface, INK, x, y + 1.4, run.width, 0.65);
                    }
                    if run.strikethrough() {
                        fill_rect(&mut surface, INK, x, y - 3.3, run.width, 0.65);
                    }
                    x += run.width;
                }
            }
        }

        if let Some(footer) = &page.footer {
            let x = (page.width_pt() - footer.width) / 2.0;
            let y = page.height_pt() - page.margin_pt() - LINE_PT + BASELINE_PT;
            let encoding = &pages.encodings[footer.face.index()];
            let font = fonts[footer.face.index()].get_or_insert_with(|| encoding.font(footer.face));
            draw_text(
                &mut surface,
                font,
                encoding,
                x,
                y,
                std::slice::from_ref(footer),
            );
        }
    }
    let bytes = document.finish().expect("valid print pages encode as PDF");
    tracing::trace!(
        page_count = pages.page_count(),
        byte_count = bytes.len(),
        "PDF encoded"
    );
    bytes
}

fn draw_text(
    surface: &mut Surface<'_>,
    font: &Font,
    encoding: &FontEncoding,
    x: f32,
    y: f32,
    runs: &[PageRun],
) {
    set_fill(surface, INK);
    let mut text = String::new();
    let mut glyphs = Vec::new();
    let mut expansions = Vec::new();
    // Keep one text object across runs in the same face, including across
    // decoration boundaries. Readers can then copy the run as continuous text.
    for run in runs {
        let offset = text.len();
        text.push_str(run.text());
        for cluster in run.glyphs.chunk_by(|a, b| a.actual_text == b.actual_text) {
            let start = glyphs.len();
            for ShapedGlyph { glyph, .. } in cluster {
                let mut glyph = glyph.clone();
                glyph.glyph_id = encoding.id(glyph.glyph_id, &run.text[glyph.text_range()]);
                glyph.text_range = offset + glyph.text_range.start..offset + glyph.text_range.end;
                glyphs.push(glyph);
            }
            if let Some(range) = &cluster[0].actual_text {
                expansions.push((
                    start..glyphs.len(),
                    offset + range.start..offset + range.end,
                ));
            }
        }
    }
    let mut origin = x;
    let mut cursor = 0;
    for (glyph_range, text_range) in expansions {
        let plain = &glyphs[cursor..glyph_range.start];
        if !plain.is_empty() {
            surface.draw_glyphs(
                Point::from_xy(origin, y),
                plain,
                font.clone(),
                &text,
                BODY_PT,
                false,
            );
            origin += plain.iter().map(|g| g.x_advance(BODY_PT)).sum::<f32>();
        }
        cursor = glyph_range.end;
        surface.start_tagged(ContentTag::Span(
            SpanTag::empty().with_actual_text(Some(&text[text_range])),
        ));
        for glyph in &glyphs[glyph_range] {
            surface.draw_glyphs(
                Point::from_xy(origin, y),
                std::slice::from_ref(glyph),
                font.clone(),
                &text,
                BODY_PT,
                false,
            );
            origin += glyph.x_advance(BODY_PT);
        }
        surface.end_tagged();
    }
    if cursor < glyphs.len() {
        surface.draw_glyphs(
            Point::from_xy(origin, y),
            &glyphs[cursor..],
            font.clone(),
            &text,
            BODY_PT,
            false,
        );
    }
}

fn set_fill(surface: &mut Surface<'_>, shade: u8) {
    surface.set_fill(Some(Fill {
        paint: luma::Color::new(shade).into(),
        ..Default::default()
    }));
}

fn fill_rect(surface: &mut Surface<'_>, shade: u8, x: f32, y: f32, w: f32, h: f32) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        set_fill(surface, shade);
        let mut path = PathBuilder::new();
        path.push_rect(rect);
        if let Some(path) = path.finish() {
            surface.draw_path(&path);
        }
    }
}
