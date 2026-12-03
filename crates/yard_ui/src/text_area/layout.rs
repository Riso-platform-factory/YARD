//! The wrapped rows of a text area: each logical line (split at `LF`) shaped
//! at the inner width, and the visual rows with their byte extents and the x
//! of each glyph boundary, so that lookups scale with a row, not a paragraph.

use gpui::{Font, Hsla, Pixels, SharedString, TextRun, UnderlineStyle, Window, WrappedLine, px};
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
pub(super) struct LayoutKey {
    pub(super) revision: u64,
    pub(super) width: Pixels,
    pub(super) font: Font,
    pub(super) font_size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) color: Hsla,
    pub(super) marked: Option<Range<usize>>,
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
    glyphs: Vec<(usize, Pixels)>,
    /// The row's width: the right edge of its last glyph.
    width: Pixels,
    /// The glyphs run in byte order.
    forward: bool,
}

pub(super) struct Layout {
    pub(super) key: LayoutKey,
    lines: Vec<Line>,
    rows: Vec<Row>,
    /// The wrap boundaries examined while building the rows.
    pub(super) wrap_visits: usize,
}

impl Layout {
    /// Shapes `text` for `key`, underlining the composing range.
    pub(super) fn shape(text: &str, key: LayoutKey, window: &Window) -> gpui::Result<Self> {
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
        let shaped = window.text_system().shape_text(
            SharedString::new(text),
            key.font_size,
            &runs,
            Some(key.width),
            None,
        )?;
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        let mut start = 0;
        let mut wrap_visits = 0;
        for shaped in shaped {
            let first_row = rows.len();
            push_rows(&mut rows, &shaped, start, lines.len(), &mut wrap_visits);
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
            wrap_visits,
        })
    }

    pub(super) fn line_height(&self) -> Pixels {
        self.key.line_height
    }

    pub(super) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn row_range(&self, row: usize) -> Range<usize> {
        self.rows[row].range.clone()
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.rows.iter().map(|row| row.range.clone())
    }

    pub(super) fn content_height(&self) -> Pixels {
        self.line_height() * self.rows.len() as f32
    }

    /// Whether a hard break (an `LF`) follows the row.
    pub(super) fn ends_with_break(&self, row: usize) -> bool {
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
    pub(super) fn row_of(&self, offset: usize, affinity: Affinity) -> usize {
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
    pub(super) fn rows_holding(&self, range: &Range<usize>) -> Range<usize> {
        let first = self.lines[self.line_of(range.start)].first_row;
        first..self.line_rows(self.line_of(range.end)).end
    }

    /// The x of the row's visual end.
    pub(super) fn row_width(&self, row: usize) -> Pixels {
        self.rows[row].width
    }

    pub(super) fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// A logical line's bytes, without its `LF`.
    pub(super) fn line_bytes(&self, line: usize) -> Range<usize> {
        let line = &self.lines[line];
        line.start..line.start + line.shaped.len()
    }

    /// A logical line's visual rows.
    pub(super) fn rows_of_line(&self, line: usize) -> Range<usize> {
        self.line_rows(line)
    }

    /// The logical line `row` belongs to, without its `LF`.
    pub(super) fn line_range_of_row(&self, row: usize) -> Range<usize> {
        let line = &self.lines[self.rows[row].line];
        line.start..line.start + line.shaped.len()
    }

    /// The logical line around `offset`, without its `LF`.
    pub(super) fn line_range(&self, offset: usize) -> Range<usize> {
        let line = &self.lines[self.line_of(offset)];
        line.start..line.start + line.shaped.len()
    }

    /// The x of `offset` in `row`, from the row's start.
    pub(super) fn x_in_row(&self, row: usize, offset: usize) -> Pixels {
        let row = &self.rows[row];
        if offset >= row.range.end && row.forward {
            return row.width;
        }
        if !row.forward {
            // One span: its start on the left, anything else on the right.
            return if offset <= row.range.start {
                Pixels::ZERO
            } else {
                row.width
            };
        }
        let glyph = row
            .glyphs
            .partition_point(|(start, _)| *start <= offset)
            .saturating_sub(1);
        row.glyphs.get(glyph).map_or(Pixels::ZERO, |(_, x)| *x)
    }

    /// The offset in `row` closest to `x`, from the row's start. A glyph's
    /// left half gives its start, its right half the next boundary.
    pub(super) fn offset_in_row(&self, row: usize, x: Pixels) -> usize {
        let row = &self.rows[row];
        if !row.forward {
            return if x < row.width / 2. {
                row.range.start
            } else {
                row.range.end
            };
        }
        let glyph = row.glyphs.partition_point(|(_, left)| *left <= x);
        if glyph == 0 {
            return row.range.start;
        }
        let (start, left) = row.glyphs[glyph - 1];
        let (end, right) = row
            .glyphs
            .get(glyph)
            .copied()
            .unwrap_or((row.range.end, row.width));
        if x < (left + right) / 2. { start } else { end }
    }

    /// The logical lines with a row in `rows`, with each line's first row.
    pub(super) fn lines_in(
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
fn push_rows(
    rows: &mut Vec<Row>,
    shaped: &WrappedLine,
    start: usize,
    line: usize,
    visits: &mut usize,
) {
    let layout = &shaped.unwrapped_layout;
    let len = shaped.len();
    let glyphs: Vec<(usize, Pixels)> = layout
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.index.min(len), glyph.position.x))
        .collect();
    // Where each glyph ends: the next glyph start in byte order.
    let mut starts: Vec<usize> = glyphs.iter().map(|(index, _)| *index).collect();
    starts.sort_unstable();
    starts.dedup();
    let end_of = |index: usize| {
        let next = starts.partition_point(|start| *start <= index);
        starts.get(next).copied().unwrap_or(len)
    };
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
        *visits += 1;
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
                .map(|(index, x)| (start + index, *x - start_x))
                .collect(),
            width: right - start_x,
            forward,
        });
        row_start = row_end;
    }
}
