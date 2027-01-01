use gpui::{
    App, IntoElement, Pixels, RenderOnce, ShapedLine, SharedString, Styled, TextRun, TextStyle,
    TruncateFrom, UnderlineStyle, Window, canvas,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const ELLIPSIS: &str = "…"; // ui-rules: punctuation for truncated text

#[derive(IntoElement)]
pub(super) struct Line {
    pub text: SharedString,
    pub underline: Option<(Range<usize>, UnderlineStyle)>,
    pub mode: TruncateFrom,
}

impl RenderOnce for Line {
    fn render(mut self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // Match Zed's single_line, including the byte offsets of any underline.
        let mut offsets = self
            .underline
            .as_ref()
            .map_or([0, 0], |(r, _)| [r.start, r.end]);
        if let Some(text) =
            ui::utils::replace_control_characters_remapping_offsets(&self.text, &mut offsets)
        {
            self.text = text.into();
            if let Some((range, _)) = &mut self.underline {
                *range = offsets[0]..offsets[1];
            }
        }

        // LabelLike supplies the inherited font, colors and clipping. Measure the
        // uncut line for intrinsic sizing, then fit it to the final flex bounds.
        let style = window.text_style();
        let height = window.pixel_snap(
            style
                .line_height
                .to_pixels(style.font_size, window.rem_size()),
        );
        let full = self.shape(0..0, &style, window);
        let width = full.width().ceil();
        canvas(
            move |bounds, window, cx| {
                let width = bounds.size.width;
                if full.width() <= width {
                    return full;
                }
                self.fit(&full, width, &style, window, cx)
            },
            move |bounds, line, window, cx| {
                let align = window.text_style().text_align;
                let width = Some(bounds.size.width);
                // A failed line is painted again with the next frame.
                line.paint_background(bounds.origin, height, align, width, window, cx)
                    .ok();
                // A failed line is painted again with the next frame.
                line.paint(bounds.origin, height, align, width, window, cx)
                    .ok();
            },
        )
        .w(width)
        .max_w_full()
        .h(height)
    }
}

impl Line {
    fn fit(
        &self,
        full: &ShapedLine,
        width: Pixels,
        style: &TextStyle,
        window: &Window,
        cx: &App,
    ) -> ShapedLine {
        let ellipsis = self.shape(0..self.text.len(), style, window);
        if ellipsis.width() > width {
            return ShapedLine::default();
        }
        let budget = width - ellipsis.width();
        let boundaries: Vec<_> = self
            .text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([self.text.len()])
            .collect();
        let count = boundaries.len() - 1;
        let suffix_start = |space: Pixels| {
            boundaries.partition_point(|&i| full.x_for_index(i) < full.width() - space)
        };
        let (mut front, mut back) = match self.mode {
            TruncateFrom::End => {
                // Keep GPUI's usual end cut, backing up to a whole grapheme.
                let mut wrapper = cx.text_system().line_wrapper(style.font(), full.font_size);
                let end = wrapper
                    .truncation_range(&self.text, width, ELLIPSIS, self.mode)
                    .map(|range| range.start)
                    .unwrap_or_else(|| full.index_for_x(budget).unwrap_or(0));
                (boundaries.partition_point(|&i| i <= end) - 1, count)
            }
            TruncateFrom::Start => (0, suffix_start(budget)),
            TruncateFrom::Middle if count >= 3 => {
                // Use GPUI's two-thirds prefix budget, reserving at least one
                // grapheme on each side when both can fit.
                let prefix = budget * (2. / 3.);
                let front = boundaries
                    .partition_point(|&i| full.x_for_index(i) <= prefix)
                    .saturating_sub(1)
                    .clamp(1, count - 2);
                (
                    front,
                    suffix_start(budget - prefix).clamp(front + 1, count - 1),
                )
            }
            TruncateFrom::Middle => return ellipsis,
        };

        // Shaping beside the ellipsis can change kerning. Check the actual line.
        while front > 0 || back < count {
            if self.mode == TruncateFrom::End {
                while front > 0
                    && self.text[boundaries[front - 1]..boundaries[front]]
                        .chars()
                        .all(|ch| ch.is_whitespace() || ch.is_ascii_punctuation())
                {
                    front -= 1;
                }
            }
            let line = self.shape(boundaries[front]..boundaries[back], style, window);
            if line.width() <= width {
                return line;
            }
            if front > count - back {
                front -= 1;
            } else {
                back += 1;
            }
        }
        ellipsis
    }

    fn shape(&self, cut: Range<usize>, style: &TextStyle, window: &Window) -> ShapedLine {
        let mut runs = Vec::new();
        let text = if cut.is_empty() {
            self.runs(0..self.text.len(), style, &mut runs);
            self.text.clone()
        } else {
            self.runs(0..cut.start, style, &mut runs);
            runs.push(style.to_run(ELLIPSIS.len()));
            self.runs(cut.end..self.text.len(), style, &mut runs);
            format!(
                "{}{ELLIPSIS}{}",
                &self.text[..cut.start],
                &self.text[cut.end..]
            )
            .into()
        };
        let size = style.font_size.to_pixels(window.rem_size());
        window.text_system().shape_line(text, size, &runs, None)
    }

    fn runs(&self, mut part: Range<usize>, style: &TextStyle, runs: &mut Vec<TextRun>) {
        if let Some((range, underline)) = &self.underline {
            let start = range.start.max(part.start);
            let end = range.end.min(part.end);
            if start < end {
                if start > part.start {
                    runs.push(style.to_run(start - part.start));
                }
                let mut run = style.to_run(end - start);
                run.underline = Some(*underline);
                runs.push(run);
                part.start = end;
            }
        }
        if !part.is_empty() {
            runs.push(style.to_run(part.len()));
        }
    }
}
