//! Headless pagination and selectable PDF output for rich text.

mod font_aliases;
mod pdf;
mod shaping;

use std::{fmt, ops::Range};

use krilla::{page::PageSettings, text::KrillaGlyph};
use unicode_linebreak::{BreakClass, break_property, linebreaks};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    RichText,
    rich_text::{SpanSnapshot, SpanStyle},
};
use shaping::{Face, Shaper};

pub use pdf::write_pdf;

const MARGIN_PT: f32 = 36.0;
const BODY_PT: f32 = 11.0;
// At 11 pt the bundled faces have an 11.28 pt ascent and a 3.02 pt descent.
const LINE_PT: f32 = 16.0;
const BASELINE_PT: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub fn size_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (210.0 * 72.0 / 25.4, 297.0 * 72.0 / 25.4),
            Self::Letter => (8.5 * 72.0, 11.0 * 72.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PrintOptions {
    pub paper: Paper,
    pub page_numbers: bool,
}

/// Owned, theme-independent content from a rich-text view.
#[derive(Clone)]
pub struct PrintDocument {
    text: String,
    spans: Vec<SpanSnapshot>,
}

impl fmt::Debug for PrintDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrintDocument")
            .field("span_count", &self.spans.len())
            .finish_non_exhaustive()
    }
}

impl PrintDocument {
    pub fn from_rich_text(rich: &RichText) -> Self {
        let (text, spans) = rich.span_snapshot();
        Self {
            text: text.to_owned(),
            spans: spans.collect(),
        }
    }

    fn runs(&self, boundaries: &[usize], offset: usize) -> Vec<(&str, SpanStyle)> {
        let mut span = self
            .spans
            .partition_point(|span| span.range.end <= offset + boundaries[0]);
        let mut runs: Vec<(Range<usize>, SpanStyle)> = Vec::new();
        for pair in boundaries.windows(2) {
            let start = offset + pair[0];
            let end = offset + pair[1];
            while self.spans[span].range.end <= start {
                span += 1;
            }
            // The span containing the first scalar chooses the face. A mark
            // can contribute decoration, which covers its whole grapheme.
            let mut style = self.spans[span].style;
            while self.spans[span].range.end < end {
                span += 1;
                let decoration = self.spans[span].style;
                style.strikethrough |= decoration.strikethrough;
                style.link |= decoration.link;
            }
            if let Some((range, previous)) = runs.last_mut()
                && *previous == style
            {
                range.end = end;
            } else {
                runs.push((start..end, style));
            }
        }
        runs.into_iter()
            .map(|(range, style)| (&self.text[range], style))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    UnsupportedScript,
    UnsupportedGlyph,
    InvalidGeometry,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnsupportedScript => "Printing does not support this writing direction.",
            Self::UnsupportedGlyph => "The print fonts cannot display some characters.",
            Self::InvalidGeometry => "The printable area is too small or has invalid dimensions.",
        })
    }
}

impl std::error::Error for Refused {}

#[derive(Clone, Debug)]
pub struct Pages {
    paper: Paper,
    settings: PageSettings,
    encodings: [pdf::FontEncoding; Face::FONTS.len()],
    pages: Vec<Page>,
}

impl Pages {
    pub fn paper(&self) -> Paper {
        self.paper
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    width: f32,
    height: f32,
    margin: f32,
}

#[derive(Clone, Debug)]
pub struct Page {
    geometry: Geometry,
    number: Option<usize>,
    footer: Option<PageRun>,
    lines: Vec<PageLine>,
}

impl Page {
    pub fn width_pt(&self) -> f32 {
        self.geometry.width
    }

    pub fn height_pt(&self) -> f32 {
        self.geometry.height
    }

    pub fn margin_pt(&self) -> f32 {
        self.geometry.margin
    }

    pub fn page_number(&self) -> Option<usize> {
        self.number
    }

    pub fn lines(&self) -> &[PageLine] {
        &self.lines
    }
}

#[derive(Clone, Debug)]
pub struct PageLine {
    text: String,
    width: f32,
    baseline: f32,
    runs: Vec<PageRun>,
}

impl PageLine {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn width_pt(&self) -> f32 {
        self.width
    }

    pub fn baseline_y_pt(&self) -> f32 {
        self.baseline
    }

    pub fn runs(&self) -> &[PageRun] {
        &self.runs
    }
}

#[derive(Clone, Debug)]
pub struct PageRun {
    text: String,
    style: SpanStyle,
    face: Face,
    glyphs: Vec<ShapedGlyph>,
    width: f32,
}

#[derive(Clone, Debug)]
struct ShapedGlyph {
    glyph: KrillaGlyph,
    actual_text: Option<Range<usize>>,
}

impl PageRun {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn bold(&self) -> bool {
        self.style.bold
    }

    pub fn italic(&self) -> bool {
        self.style.italic
    }

    pub fn strikethrough(&self) -> bool {
        self.style.strikethrough
    }

    pub fn code(&self) -> bool {
        self.style.code
    }

    pub fn underlined(&self) -> bool {
        self.style.link
    }

    pub fn width_pt(&self) -> f32 {
        self.width
    }
}

pub fn layout(document: &PrintDocument, options: PrintOptions) -> Result<Pages, Refused> {
    layout_until(document, options, &|| false)
        .map(|pages| pages.expect("layout without cancellation completes"))
}

/// Lay out pages, stopping before a paragraph when requested.
/// A stopped layout returns `Ok(None)` and discards its partial pages.
pub fn layout_until(
    document: &PrintDocument,
    options: PrintOptions,
    should_stop: &dyn Fn() -> bool,
) -> Result<Option<Pages>, Refused> {
    let (width, height) = options.paper.size_pt();
    layout_with_geometry_until(document, options, width, height, MARGIN_PT, should_stop)
}

#[doc(hidden)]
pub fn layout_with_geometry(
    document: &PrintDocument,
    options: PrintOptions,
    width: f32,
    height: f32,
    margin: f32,
) -> Result<Pages, Refused> {
    layout_with_geometry_until(document, options, width, height, margin, &|| false)
        .map(|pages| pages.expect("layout without cancellation completes"))
}

fn layout_with_geometry_until(
    document: &PrintDocument,
    options: PrintOptions,
    width: f32,
    height: f32,
    margin: f32,
    should_stop: &dyn Fn() -> bool,
) -> Result<Option<Pages>, Refused> {
    let _span = tracing::trace_span!("print-layout", span_count = document.spans.len()).entered();
    let geometry = Geometry {
        width,
        height,
        margin,
    };
    let result = paginate(document, options, geometry, should_stop);
    match &result {
        Ok(Some(pages)) => tracing::trace!(page_count = pages.page_count(), "pages laid out"),
        Ok(None) => tracing::trace!("layout stopped"),
        Err(_) => tracing::trace!(refusal_count = 1_u64, "layout refused"),
    }
    result
}

fn paginate(
    document: &PrintDocument,
    options: PrintOptions,
    geometry: Geometry,
    should_stop: &dyn Fn() -> bool,
) -> Result<Option<Pages>, Refused> {
    let Geometry {
        width,
        height,
        margin,
    } = geometry;
    let content_width = width - 2.0 * margin;
    let content_height = height - 2.0 * margin;
    let footer_height = if options.page_numbers { LINE_PT } else { 0.0 };
    let capacity = ((content_height - footer_height) / LINE_PT).floor() as usize;
    // Krilla checks the magnitude of PDF reals against 32767. Subnormal
    // dimensions cannot describe usable paper in the page coordinate system.
    const DIMENSIONS: std::ops::RangeInclusive<f32> = f32::MIN_POSITIVE..=32767.0;
    if !DIMENSIONS.contains(&width)
        || !DIMENSIONS.contains(&height)
        || !margin.is_finite()
        || margin < 0.0
        || content_width <= 0.0
        || capacity == 0
    {
        return Err(Refused::InvalidGeometry);
    }
    let settings = PageSettings::from_wh(width, height).ok_or(Refused::InvalidGeometry)?;

    shaping::validate_text(&document.text)?;
    let shaper = Shaper::new();
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in document.text.split(['\n', '\u{000B}', '\u{000C}']) {
        if should_stop() {
            return Ok(None);
        }
        // TODO(yard45): a single very long paragraph is wrapped and shaped without a cancel check, so it can still hold a cancel past the jobs' 10 s quit limit. Unblocked by checking cancel inside wrapping and shaping.
        // https://github.com/Riso-platform-factory/YARD/issues/45
        wrap_paragraph(
            document,
            paragraph,
            offset,
            content_width,
            &shaper,
            &mut lines,
        )?;
        // All hard breaks in the normalized document are single-byte characters.
        offset += paragraph.len() + 1;
    }

    let mut lines = lines.into_iter();
    let mut pages = Vec::new();
    while let Some(first) = lines.next() {
        let number = options.page_numbers.then(|| pages.len() + 1);
        let footer = number
            .map(|number| shaper.shape(&number.to_string(), SpanStyle::default()))
            .transpose()?;
        if footer.as_ref().is_some_and(|run| run.width > content_width) {
            return Err(Refused::InvalidGeometry);
        }
        let page_lines = std::iter::once(first)
            .chain(lines.by_ref().take(capacity - 1))
            .enumerate()
            .map(|(index, mut line)| {
                line.baseline = margin + BASELINE_PT + index as f32 * LINE_PT;
                line
            })
            .collect();
        pages.push(Page {
            geometry,
            number,
            footer,
            lines: page_lines,
        });
    }
    let encodings = pdf::font_encodings(&pages)?;
    Ok(Some(Pages {
        paper: options.paper,
        settings,
        encodings,
        pages,
    }))
}

fn is_soft_space(grapheme: &str) -> bool {
    let mut chars = grapheme.chars();
    chars.next().is_some_and(|ch| {
        chars.next().is_none()
            && ch.is_whitespace()
            && matches!(
                break_property(u32::from(ch)),
                BreakClass::Space | BreakClass::After
            )
    })
}

// TODO(printing-paragraph-shape-cache): PDF layout repeatedly shapes candidate lines in each
// paragraph. Shape paragraphs once and derive line widths from cached glyph runs; this is
// fixable now.
// https://github.com/Riso-platform-factory/YARD/issues/44
fn wrap_paragraph(
    document: &PrintDocument,
    paragraph: &str,
    offset: usize,
    width: f32,
    shaper: &Shaper,
    lines: &mut Vec<PageLine>,
) -> Result<(), Refused> {
    let boundaries: Vec<_> = paragraph
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .chain([paragraph.len()])
        .collect();
    let last = boundaries.len() - 1;
    let indentation = boundaries
        .windows(2)
        .take_while(|pair| is_soft_space(&paragraph[pair[0]..pair[1]]))
        .count();
    let preferred: Vec<_> = linebreaks(paragraph)
        .filter_map(|(index, _)| boundaries.binary_search(&index).ok())
        .filter(|&end| end > indentation && end < last)
        .map(|end| {
            let mut visible = end;
            while visible > indentation
                && is_soft_space(&paragraph[boundaries[visible - 1]..boundaries[visible]])
            {
                visible -= 1;
            }
            (visible, end)
        })
        .collect();

    let make_line = |start: usize, end: usize| {
        let range = offset + boundaries[start]..offset + boundaries[end];
        let runs = document
            .runs(&boundaries[start..=end], offset)
            .into_iter()
            .map(|(text, style)| shaper.shape(text, style))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PageLine {
            text: document.text[range].to_owned(),
            width: runs.iter().map(|run| run.width).sum(),
            baseline: 0.0,
            runs,
        })
    };

    if last == 0 {
        lines.push(make_line(0, 0)?);
        return Ok(());
    }

    let mut start = 0;
    while start < last {
        // Grow probes locally so that one long unbroken paragraph does not
        // require repeatedly shaping its whole remaining text.
        let (mut end, mut line) = (start + 1, make_line(start, start + 1)?);
        if line.width > width {
            return Err(Refused::InvalidGeometry);
        }
        let mut upper = last;
        while end < upper {
            let probe = end.saturating_add(end - start).min(upper);
            let candidate = make_line(start, probe)?;
            if candidate.width <= width {
                (end, line) = (probe, candidate);
            } else {
                upper = probe - 1;
                break;
            }
        }
        while end < upper {
            let probe = end + (upper - end).div_ceil(2);
            let candidate = make_line(start, probe)?;
            if candidate.width <= width {
                (end, line) = (probe, candidate);
            } else {
                upper = probe - 1;
            }
        }

        let mut next = end;
        if end < last {
            let limit = preferred.partition_point(|&(visible, _)| visible <= end);
            for &(visible, logical) in preferred[..limit]
                .iter()
                .rev()
                .take_while(|&&(visible, _)| visible > start)
            {
                if visible == end {
                    next = logical;
                    break;
                }
                let candidate = make_line(start, visible)?;
                if candidate.width <= width {
                    (next, line) = (logical, candidate);
                    break;
                }
            }
        }
        lines.push(line);
        start = next;
    }
    Ok(())
}
