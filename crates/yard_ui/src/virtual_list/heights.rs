use gpui::{ListOffset, Pixels};
use std::{cmp::Ordering, ops::Range};
use sum_tree::{Bias, ContextLessSummary, Item, SeekTarget, SumTree};

// TODO(list-heights-upstream): GPUI's ListState takes no size hint in splice and hides item heights. A size hint or a height reader in GPUI unblocks deleting this tree.
// https://github.com/Riso-platform-factory/YARD/issues/238
/// Like GPUI, keep the previous height as a hint until remeasurement replaces it.
pub(super) struct RowHeights {
    rows: SumTree<RowHeight>,
    pub estimate: Option<Pixels>,
    pub minimum: Pixels,
}

impl RowHeights {
    pub fn new(count: usize, minimum: Pixels) -> Self {
        Self {
            rows: SumTree::from_iter(std::iter::repeat_n(RowHeight(None), count), ()),
            estimate: None,
            minimum,
        }
    }

    pub fn reset(&mut self, count: usize) {
        self.rows = SumTree::from_iter(std::iter::repeat_n(RowHeight(None), count), ());
    }

    pub fn splice(&mut self, range: Range<usize>, added: usize) {
        self.replace(range, std::iter::repeat_n(RowHeight(None), added));
    }

    pub fn measure(&mut self, index: usize, height: Pixels) {
        let mut cursor = self.rows.cursor::<HeightSummary>(());
        cursor.seek(&RowIndex(index), Bias::Right);
        let changed = cursor.item().is_some_and(|row| row.0 != Some(height));
        drop(cursor);
        if changed {
            self.replace(index..index + 1, [RowHeight(Some(height))]);
        }
    }

    fn replace(&mut self, range: Range<usize>, rows: impl IntoIterator<Item = RowHeight>) {
        let mut cursor = self.rows.cursor::<HeightSummary>(());
        let mut prefix = cursor.slice(&RowIndex(range.start), Bias::Right);
        cursor.seek_forward(&RowIndex(range.end), Bias::Right);
        prefix.extend(rows, ());
        prefix.append(cursor.suffix(), ());
        drop(cursor);
        self.rows = prefix;
    }

    pub fn total(&self, hint: f64) -> f64 {
        self.rows.summary().height(hint)
    }

    /// Without an explicit estimate, the thumb size reflects measured content.
    pub fn scrollbar_extent(&self) -> f64 {
        self.rows.summary().height(
            self.estimate
                .map_or(0., |height| f64::from(f32::from(height))),
        )
    }

    pub fn offset(&self, top: ListOffset, hint: f64) -> f64 {
        let mut cursor = self.rows.cursor::<HeightSummary>(());
        cursor.seek(&RowIndex(top.item_ix), Bias::Right);
        cursor.start().height(hint) + f64::from(f32::from(top.offset_in_item))
    }

    pub fn measured_range(&self, index: usize, hint: f64) -> Option<Range<f64>> {
        let (start, end, row) =
            self.rows
                .find::<HeightSummary, _>((), &RowIndex(index), Bias::Right);
        row?.0.map(|_| start.height(hint)..end.height(hint))
    }

    pub fn measured_from(&self, index: usize) -> bool {
        let (before, ..) = self
            .rows
            .find::<HeightSummary, _>((), &RowIndex(index), Bias::Right);
        before.unknown == self.rows.summary().unknown
    }

    pub fn anchor(&self, target: f64, hint: f64) -> ListOffset {
        if target <= 0. {
            return ListOffset::default();
        }
        let mut cursor = self.rows.cursor::<HeightSummary>(());
        cursor.seek(&PixelOffset { target, hint }, Bias::Right);
        let offset_in_item = if cursor.item().is_some_and(|row| row.0.is_some()) {
            // ui-rules: converts the computed scroll offset back to GPUI coordinates.
            gpui::px((target - cursor.start().height(hint)) as f32)
        } else {
            Pixels::ZERO
        };
        ListOffset {
            item_ix: cursor.start().count,
            offset_in_item,
        }
    }

    pub fn hint(&self) -> f64 {
        f64::from(f32::from(self.estimate.unwrap_or(self.minimum)))
    }
}

#[derive(Clone)]
struct RowHeight(Option<Pixels>);

impl Item for RowHeight {
    type Summary = HeightSummary;

    fn summary(&self, (): ()) -> HeightSummary {
        HeightSummary {
            count: 1,
            unknown: usize::from(self.0.is_none()),
            measured: self.0.map_or(0., |height| f64::from(f32::from(height))),
        }
    }
}

#[derive(Clone, Default)]
struct HeightSummary {
    count: usize,
    unknown: usize,
    measured: f64,
}

impl HeightSummary {
    fn height(&self, hint: f64) -> f64 {
        self.measured + self.unknown as f64 * hint
    }
}

impl ContextLessSummary for HeightSummary {
    fn zero() -> Self {
        Self::default()
    }

    fn add_summary(&mut self, other: &Self) {
        self.count += other.count;
        self.unknown += other.unknown;
        self.measured += other.measured;
    }
}

struct RowIndex(usize);

impl SeekTarget<'_, HeightSummary, HeightSummary> for RowIndex {
    fn cmp(&self, summary: &HeightSummary, (): ()) -> Ordering {
        self.0.cmp(&summary.count)
    }
}

struct PixelOffset {
    target: f64,
    hint: f64,
}

impl SeekTarget<'_, HeightSummary, HeightSummary> for PixelOffset {
    fn cmp(&self, summary: &HeightSummary, (): ()) -> Ordering {
        self.target.total_cmp(&summary.height(self.hint))
    }
}
