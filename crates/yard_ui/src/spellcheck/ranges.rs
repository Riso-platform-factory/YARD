use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation as _;

pub(super) const MAX_RESULTS: usize = 256;
const MAX_BYTES: usize = 16 * 1024;
const BOUNDARY_BYTES: usize = 256;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Viewport {
    pub text: Arc<str>,
    slices: Vec<Slice>,
}

#[derive(Clone, PartialEq, Eq)]
struct Slice {
    source: Range<usize>,
    bytes: Range<usize>,
}

impl Viewport {
    pub fn new(text: &str, visible: &[Range<usize>]) -> Self {
        let mut slices: Vec<Slice> = Vec::new();
        let mut packed = String::new();
        for range in visible {
            let budget = MAX_BYTES.saturating_sub(packed.len());
            if budget == 0 {
                break;
            }
            let Some(source) = whole_tokens(text, range.clone(), budget) else {
                continue;
            };
            if let Some(previous) = slices.last_mut()
                && source.start <= previous.source.end
            {
                if source.end > previous.source.end {
                    packed.push_str(&text[previous.source.end..source.end]);
                    previous.source.end = source.end;
                    previous.bytes.end = packed.len();
                }
                continue;
            }
            // Separate disjoint slices without submitting the intervening text.
            if !packed.is_empty() {
                if source.len() >= budget {
                    break;
                }
                packed.push('\n');
            }
            let start = packed.len();
            packed.push_str(&text[source.clone()]);
            slices.push(Slice {
                source,
                bytes: start..packed.len(),
            });
        }
        Self {
            text: Arc::from(packed),
            slices,
        }
    }

    pub fn source_range(&self, bytes: &Range<usize>) -> Option<Range<usize>> {
        let slice = self.slices.get(
            self.slices
                .partition_point(|slice| slice.bytes.end <= bytes.start),
        )?;
        (bytes.start >= slice.bytes.start && bytes.end <= slice.bytes.end).then(|| {
            slice.source.start + (bytes.start - slice.bytes.start)
                ..slice.source.start + (bytes.end - slice.bytes.start)
        })
    }

    pub fn packed_range(&self, source: &Range<usize>) -> Option<Range<usize>> {
        let slice = self.slices.get(
            self.slices
                .partition_point(|slice| slice.source.end <= source.start),
        )?;
        (source.start >= slice.source.start && source.end <= slice.source.end).then(|| {
            slice.bytes.start + (source.start - slice.source.start)
                ..slice.bytes.start + (source.end - slice.source.start)
        })
    }
}

fn whole_tokens(text: &str, visible: Range<usize>, budget: usize) -> Option<Range<usize>> {
    if visible.is_empty() || text.get(visible.clone()).is_none() {
        return None;
    }

    let limit = visible.end.min(visible.start.saturating_add(budget));
    let lower = visible.start.saturating_sub(BOUNDARY_BYTES);
    let upper = text.len().min(limit.saturating_add(BOUNDARY_BYTES));
    // A synthetic string edge can change segmentation even before the last
    // scalar, e.g. at an apostrophe followed by a letter outside the budget.
    // Anchor both cuts at whitespace, skipping edge text if necessary.
    let is_separator = |byte: &u8| byte.is_ascii_whitespace();
    let bytes = text.as_bytes();
    let lower = if lower == 0 {
        0
    } else {
        lower + bytes[lower..limit].iter().position(is_separator)?
    };
    let upper = if upper == text.len() {
        upper
    } else {
        lower + bytes[lower..upper].iter().rposition(is_separator)? + 1
    };
    let mut tokens = text[lower..upper]
        .split_word_bound_indices()
        .map(|(offset, token)| lower + offset..lower + offset + token.len())
        .take_while(|token| token.start < limit)
        .filter(|token| {
            token.end > visible.start
                && (token.end < upper || upper == text.len())
                && token.len() <= budget
        });
    let first = tokens.next()?;
    let start = first.start;
    let end = tokens
        .take_while(|token| token.end - start <= budget)
        .last()
        .map_or(first.end, |token| token.end);

    (start.max(visible.start) < end.min(visible.end) && !text[start..end].trim().is_empty())
        .then_some(start..end)
}

pub(super) fn utf8_ranges(text: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut boundaries = vec![(0, 0)];
    let mut utf16 = 0;
    for (byte, grapheme) in text.grapheme_indices(true) {
        utf16 += grapheme.encode_utf16().count();
        boundaries.push((utf16, byte + grapheme.len()));
    }
    let to_byte = |units| {
        let index = boundaries
            .binary_search_by_key(&units, |&(units, _)| units)
            .ok()?;
        Some(boundaries[index].1)
    };
    let mut ranges: Vec<_> = ranges
        .into_iter()
        .take(MAX_RESULTS)
        .filter_map(|range| {
            if range.is_empty() {
                return None;
            }
            Some(to_byte(range.start)?..to_byte(range.end)?)
        })
        .collect();
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut furthest_end = 0;
    let mut disjoint = ranges
        .iter()
        .enumerate()
        .filter_map(|(index, range)| {
            let overlaps = range.start < furthest_end
                || ranges
                    .get(index + 1)
                    .is_some_and(|next| next.start < range.end);
            furthest_end = furthest_end.max(range.end);
            (!overlaps).then_some(range)
        })
        .peekable();

    // Match each remaining span to a whole Unicode word in the checked text.
    text.unicode_word_indices()
        .filter_map(|(start, word)| {
            let word = start..start + word.len();
            while disjoint.peek().is_some_and(|range| range.start < start) {
                disjoint.next();
            }
            disjoint.next_if(|range| **range == word).map(|_| word)
        })
        .collect()
}

pub(super) fn utf16_range(text: &str, bytes: Range<usize>) -> Range<usize> {
    let start = text[..bytes.start].encode_utf16().count();
    start..start + text[bytes].encode_utf16().count()
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    test,
    feature = "test-support"
))]
pub(super) fn utf8_char_range(text: &str, units: Range<usize>) -> Option<&str> {
    if units.is_empty() {
        return None;
    }
    let mut utf16 = 0;
    let mut start = None;
    for (byte, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if utf16 == units.start {
            start = Some(byte);
        }
        if utf16 == units.end {
            return text.get(start?..byte);
        }
        utf16 += c.len_utf16();
    }
    None
}
