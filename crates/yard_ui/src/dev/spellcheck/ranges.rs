use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation as _;

pub(super) const MAX_RESULTS: usize = 256;
const MAX_BYTES: usize = 16 * 1024;
const BOUNDARY_BYTES: usize = 256;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Viewport {
    pub text: Arc<str>,
    pub start: usize,
    pub visible: Range<usize>,
}

impl Viewport {
    pub fn new(text: &str, visible: Range<usize>) -> Self {
        if visible.is_empty() || text.get(visible.clone()).is_none() {
            return Self::default();
        }

        let limit = visible.end.min(visible.start.saturating_add(MAX_BYTES));
        let lower = visible.start.saturating_sub(BOUNDARY_BYTES);
        let upper = text.len().min(limit.saturating_add(BOUNDARY_BYTES));
        // A synthetic string edge can change segmentation even before the last
        // scalar, e.g. at an apostrophe followed by a letter outside the budget.
        // Anchor both cuts at whitespace, skipping edge text if necessary.
        let is_separator = |byte: &u8| byte.is_ascii_whitespace();
        let bytes = text.as_bytes();
        let lower = if lower == 0 {
            0
        } else if let Some(offset) = bytes[lower..limit].iter().position(is_separator) {
            lower + offset
        } else {
            return Self::default();
        };
        let upper = if upper == text.len() {
            upper
        } else if let Some(offset) = bytes[lower..upper].iter().rposition(is_separator) {
            lower + offset + 1
        } else {
            return Self::default();
        };
        let mut tokens = text[lower..upper]
            .split_word_bound_indices()
            .map(|(offset, token)| lower + offset..lower + offset + token.len())
            .take_while(|token| token.start < limit)
            .filter(|token| {
                token.end > visible.start
                    && (token.end < upper || upper == text.len())
                    && token.len() <= MAX_BYTES
            });
        let Some(first) = tokens.next() else {
            return Self::default();
        };
        let start = first.start;
        let end = tokens
            .take_while(|token| token.end - start <= MAX_BYTES)
            .last()
            .map_or(first.end, |token| token.end);

        let visible = start.max(visible.start)..end.min(visible.end);
        if visible.is_empty() || text[start..end].trim().is_empty() {
            return Self::default();
        }
        Self {
            text: Arc::from(&text[start..end]),
            start,
            visible,
        }
    }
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
