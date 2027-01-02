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

/// Shaped ink for a native printer, in points from the paper corner.
#[cfg(windows)]
pub struct NativePrintRun {
    pub font: &'static [u8],
    pub code: bool,
    pub bold: bool,
    pub italic: bool,
    pub glyphs: Vec<(u16, f32, f32)>,
    pub rectangles: Vec<(f32, f32, f32, f32)>,
}

#[cfg(windows)]
impl Pages {
    /// Returns each page's shaped ink runs for native Windows printing.
    pub fn native_print_runs(&self) -> Vec<Vec<NativePrintRun>> {
        use krilla::text::Glyph as _;
        self.pages()
            .iter()
            .map(|page| {
                let mut result = Vec::new();
                let mut append = |run: &PageRun, mut x: f32, y: f32| {
                    let left = x;
                    let glyphs = run
                        .glyphs
                        .iter()
                        .map(|shaped| {
                            let g = &shaped.glyph;
                            let point = (
                                g.glyph_id.to_u32() as u16,
                                x + g.x_offset(BODY_PT),
                                y - g.y_offset(BODY_PT),
                            );
                            x += g.x_advance(BODY_PT);
                            point
                        })
                        .collect();
                    let mut rectangles = Vec::new();
                    if run.underlined() {
                        rectangles.push((left, y + 1.4, left + run.width, y + 2.05));
                    }
                    if run.strikethrough() {
                        rectangles.push((left, y - 3.3, left + run.width, y - 2.65));
                    }
                    result.push(NativePrintRun {
                        font: run.face.bytes(),
                        code: run.code(),
                        bold: run.bold(),
                        italic: run.italic(),
                        glyphs,
                        rectangles,
                    });
                };
                for line in &page.lines {
                    let mut x = page.margin_pt();
                    for run in &line.runs {
                        append(run, x, line.baseline);
                        x += run.width;
                    }
                }
                if let Some(footer) = &page.footer {
                    append(
                        footer,
                        (page.width_pt() - footer.width) / 2.0,
                        page.height_pt() - page.margin_pt() - LINE_PT + BASELINE_PT,
                    );
                }
                result
            })
            .collect()
    }
}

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
    // PDF text ranges partition clusters for selection; only the original
    // shaping cluster can establish whether a cut preserves substitutions.
    cluster: Range<usize>,
    unsafe_to_break: bool,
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

#[cfg(any(test, feature = "test-support"))]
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
        if wrap_paragraph(
            document,
            paragraph,
            offset,
            content_width,
            &shaper,
            &mut lines,
            should_stop,
        )?
        .is_none()
        {
            return Ok(None);
        }
        // All hard breaks in the normalized document are single-byte characters.
        offset += paragraph.len() + 1;
    }

    let mut lines = lines.into_iter();
    let mut pages = Vec::new();
    while let Some(first) = lines.next() {
        if should_stop() {
            return Ok(None);
        }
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

fn wrap_paragraph(
    document: &PrintDocument,
    paragraph: &str,
    offset: usize,
    width: f32,
    shaper: &Shaper,
    lines: &mut Vec<PageLine>,
    should_stop: &dyn Fn() -> bool,
) -> Result<Option<()>, Refused> {
    // Short paragraphs are already bounded work and retain their paragraph
    // polling cadence. Long ones also poll inside preparation and shaping.
    let should_stop = &|| paragraph.len() >= 1024 && should_stop();
    let mut boundaries = Vec::new();
    for (count, (index, _)) in paragraph.grapheme_indices(true).enumerate() {
        if count.is_multiple_of(1024) && should_stop() {
            return Ok(None);
        }
        boundaries.push(index);
    }
    boundaries.push(paragraph.len());
    let last = boundaries.len() - 1;
    let indentation = boundaries
        .windows(2)
        .take_while(|pair| is_soft_space(&paragraph[pair[0]..pair[1]]))
        .count();
    let mut preferred = Vec::new();
    for (count, end) in linebreaks(paragraph)
        .filter_map(|(index, _)| boundaries.binary_search(&index).ok())
        .filter(|&end| end > indentation && end < last)
        .enumerate()
    {
        if count.is_multiple_of(1024) && should_stop() {
            return Ok(None);
        }
        let mut visible = end;
        while visible > indentation
            && is_soft_space(&paragraph[boundaries[visible - 1]..boundaries[visible]])
        {
            visible -= 1;
        }
        preferred.push((visible, end));
    }

    let mut shaped = Vec::new();
    let mut run_offset = 0;
    for (text, style) in document.runs(&boundaries, offset) {
        match shaper.shape_until(text, style, should_stop) {
            Ok(Some(run)) => shaped.push((run_offset, run)),
            Ok(None) => return Ok(None),
            // Preserve the old order of refusals: an earlier candidate may be
            // too wide before layout ever reaches this unsupported glyph.
            Err(_) => {
                shaped.clear();
                break;
            }
        }
        run_offset += text.len();
    }
    let mut unsafe_boundaries = vec![shaped.is_empty(); boundaries.len()];
    for (index, &boundary) in boundaries.iter().enumerate() {
        if index.is_multiple_of(1024) && should_stop() {
            return Ok(None);
        }
        for (base, run) in &shaped {
            if boundary <= *base || boundary >= base + run.text.len() {
                continue;
            }
            let local = boundary - base;
            let glyph_index = run
                .glyphs
                .partition_point(|glyph| glyph.cluster.start < local);
            unsafe_boundaries[index] |= run.glyphs[..glyph_index]
                .last()
                .is_some_and(|glyph| glyph.cluster.end > local)
                || run.glyphs[glyph_index..]
                    .first()
                    .is_some_and(|glyph| glyph.unsafe_to_break);
        }
    }
    let make_line = |start: usize, end: usize| -> Result<Option<PageLine>, Refused> {
        if should_stop() {
            return Ok(None);
        }
        // A paragraph slice is exact only when both cuts preserve shaping.
        // Resolve unsafe cuts before either accepting or rejecting a probe.
        if unsafe_boundaries[start] || unsafe_boundaries[end] {
            let mut runs = Vec::new();
            for (text, style) in document.runs(&boundaries[start..=end], offset) {
                let Some(run) = shaper.shape_until(text, style, should_stop)? else {
                    return Ok(None);
                };
                runs.push(run);
            }
            return Ok(Some(PageLine {
                text: paragraph[boundaries[start]..boundaries[end]].to_owned(),
                width: runs.iter().map(|run| run.width).sum(),
                baseline: 0.0,
                runs,
            }));
        }
        let start = boundaries[start];
        let end = boundaries[end];
        let mut runs = Vec::new();
        for (base, source) in &shaped {
            let from = start.saturating_sub(*base);
            let to = end.saturating_sub(*base).min(source.text.len());
            if from >= to {
                continue;
            }
            let mut run = PageRun {
                text: source.text[from..to].to_owned(),
                style: source.style,
                face: source.face,
                glyphs: Vec::new(),
                width: 0.0,
            };
            let first = source
                .glyphs
                .partition_point(|glyph| glyph.glyph.text_range.start < from);
            let last = source
                .glyphs
                .partition_point(|glyph| glyph.glyph.text_range.start < to);
            run.glyphs = source.glyphs[first..last]
                .iter()
                .cloned()
                .map(|mut shaped| {
                    shaped.cluster = shaped.cluster.start - from..shaped.cluster.end - from;
                    shaped.glyph.text_range = shaped.glyph.text_range.start - from
                        ..shaped.glyph.text_range.end.min(to) - from;
                    shaped.actual_text = shaped
                        .actual_text
                        .map(|range| range.start.saturating_sub(from)..range.end.min(to) - from);
                    shaped
                })
                .collect();
            run.width = run
                .glyphs
                .iter()
                .map(|glyph| glyph.glyph.x_advance * BODY_PT)
                .sum();
            runs.push(run);
        }
        Ok(Some(PageLine {
            text: paragraph[start..end].to_owned(),
            width: runs.iter().map(|run| run.width).sum(),
            baseline: 0.0,
            runs,
        }))
    };

    if last == 0 {
        let Some(line) = make_line(0, 0)? else {
            return Ok(None);
        };
        lines.push(line);
        return Ok(Some(()));
    }

    let mut start = 0;
    while start < last {
        // Grow probes locally so that one long unbroken paragraph does not
        // require repeatedly shaping its whole remaining text.
        let Some(mut line) = make_line(start, start + 1)? else {
            return Ok(None);
        };
        let mut end = start + 1;
        if line.width > width {
            return Err(Refused::InvalidGeometry);
        }
        let mut upper = last;
        while end < upper {
            let probe = end.saturating_add(end - start).min(upper);
            let Some(candidate) = make_line(start, probe)? else {
                return Ok(None);
            };
            if candidate.width <= width {
                (end, line) = (probe, candidate);
            } else {
                upper = probe - 1;
                break;
            }
        }
        while end < upper {
            let probe = end + (upper - end).div_ceil(2);
            let Some(candidate) = make_line(start, probe)? else {
                return Ok(None);
            };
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
                let Some(candidate) = make_line(start, visible)? else {
                    return Ok(None);
                };
                if candidate.width <= width {
                    (next, line) = (logical, candidate);
                    break;
                }
            }
        }
        lines.push(line);
        start = next;
    }
    Ok(Some(()))
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn layout_with_shape_count_for_tests(
    document: &PrintDocument,
    options: PrintOptions,
    width: f32,
    height: f32,
    margin: f32,
) -> Result<(Pages, usize), Refused> {
    shaping::SHAPE_COUNT.with(|count| count.set(0));
    let pages = layout_with_geometry(document, options, width, height, margin)?;
    Ok((pages, shaping::SHAPE_COUNT.with(|count| count.get())))
}
