//! The wrapped rows of a text area: each logical line (split at `LF`) shaped
//! at the inner width, and the visual rows with their byte extents and the x
//! of each glyph boundary, so that lookups scale with a row, not a paragraph.

use crate::text_input::{
    PositionedGlyph, cluster_end, editing::Boundaries, glyph_starts, glyph_underlines,
    visible_glyph_ranges,
};
use gpui::{
    Bounds, Font, Hsla, Pixels, Point, SharedString, TextRun, UnderlineStyle, Window, WrappedLine,
    point, px, size,
};
use std::ops::Range;

/// Which of two visual rows a caret belongs to when a soft break makes the
/// end of one row and the start of the next the same byte offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Affinity {
    /// The earlier row: the caret sits at its end.
    Upstream,
    /// The later row: the caret sits at its start.
    #[default]
    Downstream,
}

/// What the shaped rows depend on. A change of any of them shapes again; a
/// caret blink or a scroll does not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutKey {
    pub(crate) revision: u64,
    pub(crate) width: Pixels,
    pub(crate) font: Font,
    pub(crate) font_size: Pixels,
    pub(crate) line_height: Pixels,
    pub(crate) color: Hsla,
    pub(crate) marked: Option<Range<usize>>,
}

#[derive(Clone, Copy)]
pub(crate) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    TextStart,
    TextEnd,
}

impl Motion {
    pub(crate) fn is_vertical(self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::PageUp | Self::PageDown)
    }

    pub(crate) fn needs_layout(self) -> bool {
        self.is_vertical() || matches!(self, Self::RowStart | Self::RowEnd)
    }

    /// macOS extends to a document edge from the far end of the selection.
    pub(crate) fn selection_anchor(self, range: Range<usize>) -> Option<usize> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        match self {
            Self::TextStart => Some(range.end),
            Self::TextEnd => Some(range.start),
            _ => None,
        }
    }

    pub(crate) fn target(
        self,
        text: &Boundaries<'_>,
        layout: Option<&Layout>,
        (cursor, affinity): (usize, Affinity),
        preferred_x: &mut Option<Pixels>,
        page_rows: usize,
    ) -> Option<(usize, Affinity)> {
        use Affinity::{Downstream, Upstream};
        Some(match self {
            Self::Left => (text.previous_grapheme(cursor), Downstream),
            Self::Right => (text.next_grapheme(cursor), Upstream),
            Self::WordLeft => (text.previous_word(cursor), Downstream),
            Self::WordRight => (text.next_word(cursor), Upstream),
            Self::TextStart => (0, Downstream),
            Self::TextEnd => (text.len(), Upstream),
            Self::RowStart | Self::RowEnd => {
                let layout = layout?;
                let row = layout.row_range(layout.row_of(cursor, affinity));
                if matches!(self, Self::RowStart) {
                    (row.start, Downstream)
                } else {
                    (row.end, Upstream)
                }
            }
            Self::Up | Self::Down | Self::PageUp | Self::PageDown => {
                let layout = layout?;
                let row = layout.row_of(cursor, affinity);
                let x = *preferred_x.get_or_insert_with(|| layout.x_in_row(row, cursor));
                let rows = if matches!(self, Self::Up | Self::Down) {
                    1
                } else {
                    page_rows
                };
                let up = matches!(self, Self::Up | Self::PageUp);
                let target = if up {
                    row.saturating_sub(rows)
                } else {
                    (row + rows).min(layout.row_count() - 1)
                };
                if target == row {
                    // At the first or last row, native macOS views move to the text edge.
                    return Some(if !cfg!(target_os = "macos") {
                        (cursor, affinity)
                    } else if up {
                        (0, Downstream)
                    } else {
                        (text.len(), Upstream)
                    });
                }
                let offset =
                    layout.grapheme_boundary_in_row(text, target, layout.offset_in_row(target, x));
                (offset, layout.row_affinity(target, offset))
            }
        })
    }
}

struct Line {
    /// The byte offset of the line's first character.
    start: usize,
    shaped: WrappedLine,
    /// The index of the line's first visual row.
    first_row: usize,
    /// Whether the line's rows run in byte order. A row whose glyphs run
    /// backwards (right-to-left text) is not, and is searched linearly.
    ordered: bool,
}

struct Row {
    /// The bytes the row shows, lowest to highest.
    range: Range<usize>,
    line: usize,
    /// The glyphs' byte offsets and their x from the row's start, in visual
    /// order.
    glyphs: Vec<PositionedGlyph>,
    first_glyph_offset: Pixels,
    /// The row's width: the right edge of its last glyph.
    width: Pixels,
    /// The glyphs run in byte order.
    forward: bool,
}

pub(crate) struct Layout {
    pub(crate) key: LayoutKey,
    lines: Vec<Line>,
    rows: Vec<Row>,
    /// The wrap boundaries examined while building the rows.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) wrap_visits: usize,
}

impl Layout {
    /// Shapes `text` for `key`, underlining the composing range.
    pub(crate) fn shape(text: &str, key: LayoutKey, window: &Window) -> gpui::Result<Self> {
        let run = |len: usize, underlined: bool| TextRun {
            len,
            font: key.font.clone(),
            color: key.color,
            background_color: None,
            underline: underlined.then_some(UnderlineStyle {
                color: Some(key.color),
                thickness: px(1.), // ui-rules: 1 px IME underline
                wavy: false,
            }),
            strikethrough: None,
        };
        let runs = match &key.marked {
            Some(marked) if marked.end <= text.len() => vec![
                run(marked.start, false),
                run(marked.len(), true),
                run(text.len() - marked.end, false),
            ],
            _ => vec![run(text.len(), false)],
        };
        let runs: Vec<_> = runs.into_iter().filter(|run| run.len > 0).collect();
        Self::shape_runs(text, &runs, key, window)
    }

    pub(crate) fn shape_runs(
        text: &str,
        runs: &[TextRun],
        key: LayoutKey,
        window: &Window,
    ) -> gpui::Result<Self> {
        let shaped = window.text_system().shape_text(
            SharedString::new(text),
            key.font_size,
            runs,
            (key.width < Pixels::MAX).then_some(key.width),
            None,
        )?;
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        let mut start = 0;
        #[cfg(any(test, feature = "test-support"))]
        let mut wrap_visits = 0;
        for shaped in shaped {
            let first_row = rows.len();
            #[cfg(any(test, feature = "test-support"))]
            {
                wrap_visits += shaped.wrap_boundaries.len();
            }
            push_rows(&mut rows, &shaped, start, lines.len());
            let line_rows = &rows[first_row..];
            let ordered = line_rows.iter().all(|row| row.forward)
                && line_rows
                    .windows(2)
                    .all(|pair| pair[0].range.end <= pair[1].range.start);
            let len = shaped.len();
            lines.push(Line {
                start,
                shaped,
                first_row,
                ordered,
            });
            start += len + 1;
        }
        if lines.is_empty() {
            rows.push(Row {
                range: 0..0,
                line: 0,
                glyphs: Vec::new(),
                first_glyph_offset: Pixels::ZERO,
                width: Pixels::ZERO,
                forward: true,
            });
            lines.push(Line {
                start: 0,
                shaped: WrappedLine::default(),
                first_row: 0,
                ordered: true,
            });
        }
        Ok(Self {
            key,
            lines,
            rows,
            #[cfg(any(test, feature = "test-support"))]
            wrap_visits,
        })
    }

    /// The offset and row under a point in the window. A point above or below
    /// the rows lands on the first or last row; below the text, at its end.
    pub(crate) fn hit(
        &self,
        origin: Point<Pixels>,
        position: Point<Pixels>,
        text: &Boundaries<'_>,
    ) -> (usize, Affinity) {
        let content_y = position.y - origin.y;
        if content_y >= self.content_height() {
            return (text.len(), Affinity::Upstream);
        }
        let row = ((content_y.max(Pixels::ZERO) / self.line_height()).floor() as usize)
            .min(self.row_count() - 1);
        let offset = self.grapheme_boundary_in_row(
            text,
            row,
            self.offset_in_row(row, position.x - origin.x),
        );
        (offset, self.row_affinity(row, offset))
    }

    /// The end of a visual row belongs to the row before a soft break.
    fn row_affinity(&self, row: usize, offset: usize) -> Affinity {
        let range = self.row_range(row);
        if offset == range.end && offset != range.start {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        }
    }

    fn grapheme_boundary_in_row(&self, text: &Boundaries<'_>, row: usize, offset: usize) -> usize {
        let line = self.line_range_of_row(row);
        text.grapheme_boundary(offset.clamp(line.start, line.end))
    }

    pub(crate) fn word_range(&self, text: &Boundaries<'_>, offset: usize) -> Range<usize> {
        let line = self.line_range(offset);
        let word = text.word_at(offset);
        let start = word.start.clamp(line.start, line.end);
        start..word.end.clamp(start, line.end)
    }

    pub(crate) fn row_origin(&self, origin: Point<Pixels>, row: usize) -> Point<Pixels> {
        point(origin.x, origin.y + self.line_height() * row as f32)
    }

    /// One rectangle per visual row of `range` among `rows`, in row order, at
    /// most `limit` of them. Selection includes a small space for each hard
    /// break, while link hit boxes only cover the visible text.
    pub(crate) fn fragments(
        &self,
        origin: Point<Pixels>,
        range: Range<usize>,
        rows: Range<usize>,
        limit: usize,
        show_hard_breaks: bool,
    ) -> Vec<Bounds<Pixels>> {
        self.row_fragments(origin, range, rows, show_hard_breaks)
            .take(limit)
            .map(|(_, bounds)| bounds)
            .collect()
    }

    pub(crate) fn row_fragments(
        &self,
        origin: Point<Pixels>,
        range: Range<usize>,
        rows: Range<usize>,
        show_hard_breaks: bool,
    ) -> impl Iterator<Item = (usize, Bounds<Pixels>)> + '_ {
        let break_width = self.line_height() * 0.3;
        // Rows need not be in byte order (right-to-left text): each candidate
        // row is intersected with the range.
        let holding = self.rows_holding(&range);
        (holding.start.max(rows.start)..holding.end.min(rows.end)).filter_map(move |row| {
            let extent = self.row_range(row);
            let start = range.start.max(extent.start);
            let end = range.end.min(extent.end);
            // The break cell belongs to the row that ends the logical line.
            let selects_break = show_hard_breaks && self.ends_with_break(row) && {
                let lf = self.line_range_of_row(row).end;
                range.start <= lf && range.end > lf
            };
            let intersects = start < end;
            if !intersects
                && !selects_break
                && !(show_hard_breaks && extent.is_empty() && range.is_empty())
            {
                return None;
            }
            let origin = self.row_origin(origin, row);
            let (left, mut right) = if intersects {
                let left = self.x_in_row(row, start);
                (left, self.x_in_row(row, end).max(left))
            } else if selects_break {
                let end = self.row_width(row);
                (end, end)
            } else {
                let at = self.x_in_row(row, start);
                (at, at)
            };
            if selects_break {
                right = right.max(self.row_width(row)) + break_width;
            }
            Some((
                row,
                Bounds::new(
                    point(origin.x + left, origin.y),
                    // ui-rules: 1 px selection line for an empty fragment
                    size((right - left).max(px(1.)), self.line_height()),
                ),
            ))
        })
    }

    /// Whether glyphs on the visual row advance in byte order.
    pub(crate) fn row_is_forward(&self, row: usize) -> bool {
        self.rows[row].forward
    }

    pub(crate) fn line_height(&self) -> Pixels {
        self.key.line_height
    }

    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn row_range(&self, row: usize) -> Range<usize> {
        self.rows[row].range.clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn rows(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.rows.iter().map(|row| row.range.clone())
    }

    pub(crate) fn content_height(&self) -> Pixels {
        self.line_height() * self.rows.len() as f32
    }

    /// Whether a hard break (an `LF`) follows the row.
    pub(crate) fn ends_with_break(&self, row: usize) -> bool {
        let line = self.rows[row].line;
        line + 1 < self.lines.len() && self.lines[line + 1].first_row == row + 1
    }

    fn line_of(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|line| line.start <= offset)
            .saturating_sub(1)
    }

    fn line_rows(&self, line: usize) -> Range<usize> {
        let first = self.lines[line].first_row;
        let end = self
            .lines
            .get(line + 1)
            .map_or(self.rows.len(), |next| next.first_row);
        first..end
    }

    /// The row a caret at `offset` is on.
    pub(crate) fn row_of(&self, offset: usize, affinity: Affinity) -> usize {
        let line = self.line_of(offset);
        let rows = self.line_rows(line);
        if !self.lines[line].ordered {
            // Right-to-left rows are not in byte order: look through the line.
            return rows
                .clone()
                .find(|&row| self.rows[row].range.contains(&offset))
                .or_else(|| rows.clone().find(|&row| self.rows[row].range.end == offset))
                .unwrap_or(rows.start);
        }
        let row = rows.start
            + self.rows[rows.clone()]
                .partition_point(|row| row.range.start <= offset)
                .saturating_sub(1);
        let soft_start = row > rows.start
            && self.rows[row].range.start == offset
            && self.rows[row - 1].range.end == offset;
        if affinity == Affinity::Upstream && soft_start {
            row - 1
        } else {
            row
        }
    }

    /// The rows of the logical lines that hold the bytes of `range`. Rows of
    /// one line need not be in byte order (right-to-left text).
    pub(crate) fn rows_holding(&self, range: &Range<usize>) -> Range<usize> {
        let first = self.lines[self.line_of(range.start)].first_row;
        first..self.line_rows(self.line_of(range.end)).end
    }

    pub(super) fn spelling_ranges(
        &self,
        origin: Point<Pixels>,
        clip: Bounds<Pixels>,
        rows: Range<usize>,
        ranges: &mut Vec<Range<usize>>,
    ) {
        if clip.size.width <= Pixels::ZERO || clip.size.height <= Pixels::ZERO {
            return;
        }
        for row in rows {
            let top = self.row_origin(origin, row).y;
            if top >= clip.bottom() || top + self.line_height() <= clip.top() {
                continue;
            }
            let row = &self.rows[row];
            let x = origin.x + row.first_glyph_offset;
            visible_glyph_ranges(
                &row.glyphs,
                row.width,
                clip.left() - x..clip.right() - x,
                ranges,
            );
        }
    }

    pub(super) fn spelling_fragments(
        &self,
        origin: Point<Pixels>,
        range: Range<usize>,
        rows: Range<usize>,
    ) -> impl Iterator<Item = (Point<Pixels>, Pixels)> + '_ {
        let holding = self.rows_holding(&range);
        (holding.start.max(rows.start)..holding.end.min(rows.end)).flat_map(move |index| {
            let row = &self.rows[index];
            let origin = self.row_origin(origin, index)
                + point(row.first_glyph_offset, self.underline_y(index));
            glyph_underlines(&row.glyphs, row.width, range.clone(), origin)
        })
    }

    fn underline_y(&self, row: usize) -> Pixels {
        let metrics = &self.lines[self.rows[row].line].shaped.unwrapped_layout;
        gpui::underline_y_offset(self.line_height(), metrics.ascent, metrics.descent)
    }

    /// The x of the row's visual end.
    pub(crate) fn row_width(&self, row: usize) -> Pixels {
        self.rows[row].width
    }

    pub(crate) fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// A logical line's bytes, without its `LF`.
    pub(crate) fn line_bytes(&self, line: usize) -> Range<usize> {
        let line = &self.lines[line];
        line.start..line.start + line.shaped.len()
    }

    /// A logical line's visual rows.
    pub(crate) fn rows_of_line(&self, line: usize) -> Range<usize> {
        self.line_rows(line)
    }

    /// The logical line `row` belongs to, without its `LF`.
    pub(crate) fn line_range_of_row(&self, row: usize) -> Range<usize> {
        let line = &self.lines[self.rows[row].line];
        line.start..line.start + line.shaped.len()
    }

    /// The logical line around `offset`, without its `LF`.
    pub(crate) fn line_range(&self, offset: usize) -> Range<usize> {
        let line = &self.lines[self.line_of(offset)];
        line.start..line.start + line.shaped.len()
    }

    /// The x of `offset` in `row`, from the row's start.
    pub(crate) fn x_in_row(&self, row: usize, offset: usize) -> Pixels {
        let forward = self.row_is_forward(row);
        let row = &self.rows[row];
        if offset >= row.range.end && forward {
            return row.width;
        }
        if !forward {
            // One span: its start on the left, anything else on the right.
            return if offset <= row.range.start {
                Pixels::ZERO
            } else {
                row.width
            };
        }
        let glyph = row
            .glyphs
            .partition_point(|glyph| glyph.bytes.start <= offset)
            .saturating_sub(1);
        row.glyphs.get(glyph).map_or(Pixels::ZERO, |glyph| glyph.x)
    }

    /// The offset in `row` closest to `x`, from the row's start. A glyph's
    /// left half gives its start, its right half the next boundary.
    pub(crate) fn offset_in_row(&self, row: usize, x: Pixels) -> usize {
        let row = &self.rows[row];
        if !row.forward {
            return if x < row.width / 2. {
                row.range.start
            } else {
                row.range.end
            };
        }
        let glyph = row.glyphs.partition_point(|glyph| glyph.x <= x);
        if glyph == 0 {
            return row.range.start;
        }
        let left = &row.glyphs[glyph - 1];
        let (end, right) = row
            .glyphs
            .get(glyph)
            .map_or((row.range.end, row.width), |glyph| {
                (glyph.bytes.start, glyph.x)
            });
        if x < (left.x + right) / 2. {
            left.bytes.start
        } else {
            end
        }
    }

    /// The logical lines with a row in `rows`, with each line's first row.
    pub(crate) fn lines_in(
        &self,
        rows: Range<usize>,
    ) -> impl Iterator<Item = (&WrappedLine, usize)> + '_ {
        let first = if rows.start < self.rows.len() {
            self.rows[rows.start].line
        } else {
            self.lines.len()
        };
        self.lines[first..]
            .iter()
            .take_while(move |line| line.first_row < rows.end)
            .map(|line| (&line.shaped, line.first_row))
    }
}

/// Adds the visual rows of one shaped logical line that starts at `start`.
fn push_rows(rows: &mut Vec<Row>, shaped: &WrappedLine, start: usize, line: usize) {
    let layout = &shaped.unwrapped_layout;
    let len = shaped.len();
    let glyphs: Vec<(usize, Pixels)> = layout
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.index.min(len), glyph.position.x))
        .collect();
    let starts = glyph_starts(&glyphs);
    let end_of = |index| cluster_end(&starts, index, len);
    // The glyph indexes, in visual order, where each wrapped row begins. GPUI
    // gives the boundaries in run order, so each is visited once.
    let mut run_starts = Vec::with_capacity(layout.runs.len());
    let mut glyph_ix = 0;
    for run in &layout.runs {
        run_starts.push(glyph_ix);
        glyph_ix += run.glyphs.len();
    }
    let mut breaks: Vec<usize> = Vec::with_capacity(shaped.wrap_boundaries.len());
    for wrap in shaped.wrap_boundaries.iter() {
        if let Some(run_start) = run_starts.get(wrap.run_ix) {
            breaks.push(run_start + wrap.glyph_ix);
        }
    }
    breaks.sort_unstable();
    let mut row_start = 0;
    for row_end in breaks.into_iter().chain([glyphs.len()]) {
        let row_glyphs = &glyphs[row_start.min(glyphs.len())..row_end.max(row_start)];
        let start_x = row_glyphs.first().map_or(Pixels::ZERO, |(_, x)| *x);
        let right = glyphs
            .get(row_end)
            .map_or(layout.width, |(_, x)| *x)
            .max(start_x);
        let low = row_glyphs.iter().map(|(index, _)| *index).min();
        let high = row_glyphs.iter().map(|(index, _)| *index).max();
        let range = match (low, high) {
            (Some(low), Some(high)) => start + low..start + end_of(high),
            // A row without glyphs: the empty line, or the line's end.
            _ => {
                let at = start + if row_start == 0 { 0 } else { len };
                at..at
            }
        };
        let forward = row_glyphs.windows(2).all(|pair| pair[0].0 <= pair[1].0);
        rows.push(Row {
            range,
            line,
            glyphs: row_glyphs
                .iter()
                .map(|&(index, x)| PositionedGlyph {
                    bytes: start + index..start + end_of(index),
                    x: x - start_x,
                })
                .collect(),
            first_glyph_offset: if row_start == 0 {
                start_x
            } else {
                Pixels::ZERO
            },
            width: right - start_x,
            forward,
        });
        row_start = row_end;
    }
}
