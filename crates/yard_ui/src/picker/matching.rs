use super::PickerItem;
use std::{ops::Range, sync::OnceLock};
use unicode_segmentation::UnicodeSegmentation;
use yard_i18n::{search_key, search_key_chars};

/// Smaller ranks win. A contiguous word prefix outranks a subsequence
/// even when the latter hits more word starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct MatchRank {
    non_prefix_words: usize,
    /// How many query words are not a complete word of the candidate.
    non_whole_words: usize,
    /// `false` when the candidate starts with the first query word.
    first_not_at_start: bool,
    /// How many matched query characters did NOT land at a word start.
    non_word_starts: usize,
    /// `false` when the first matched character is at a word start, so
    /// leading word-start matches beat interior ones with equal counts.
    first_inside_word: bool,
    /// Number of skipped candidate characters between matched positions.
    gaps: usize,
}

struct Candidate {
    chars: Vec<char>,
    word_starts: Vec<bool>,
}

#[derive(Clone, Copy)]
enum WordMatch {
    Subsequence,
    Run,
}

impl Candidate {
    fn new(chars: Vec<char>) -> Self {
        let word_starts = chars
            .iter()
            .enumerate()
            .map(|(index, ch)| {
                ch.is_alphanumeric() && (index == 0 || !chars[index - 1].is_alphanumeric())
            })
            .collect();
        Self { chars, word_starts }
    }
}

pub(super) fn query_words(query: &str) -> Vec<Vec<char>> {
    search_key(&query.replace("::", " ").replace('_', " "))
        .split_whitespace()
        .map(|word| word.chars().collect())
        .collect()
}

struct SearchKeys {
    label: Candidate,
    offsets: Vec<Range<usize>>,
    alias: Option<Candidate>,
}

impl SearchKeys {
    fn new(item: &PickerItem) -> Self {
        let mut chars = Vec::with_capacity(item.label.len());
        let mut offsets = Vec::with_capacity(item.label.len());
        for (start, grapheme) in item.label.grapheme_indices(true) {
            for ch in search_key_chars(grapheme) {
                chars.push(ch);
                offsets.push(start..start + grapheme.len());
            }
        }
        let alias = item
            .alias
            .as_ref()
            .map(|alias| search_key_chars(alias).collect())
            .filter(|alias| *alias != chars)
            .map(Candidate::new);
        Self {
            label: Candidate::new(chars),
            offsets,
            alias,
        }
    }

    fn marks(&self, positions: &mut [usize]) -> Vec<Range<usize>> {
        positions.sort_unstable();
        let mut marks: Vec<Range<usize>> = Vec::new();
        for &position in positions.iter() {
            let range = &self.offsets[position];
            if let Some(last) = marks.last_mut()
                && range.start <= last.end
            {
                last.end = range.end;
            } else {
                marks.push(range.clone());
            }
        }
        marks
    }
}

impl Candidate {
    fn match_words(
        &self,
        words: &[Vec<char>],
        positions: &mut Vec<usize>,
        mode: WordMatch,
    ) -> Option<MatchRank> {
        let mut rank = MatchRank::default();
        for (index, word) in words.iter().enumerate() {
            let part = self.match_word(word, positions, mode)?;
            if index == 0 {
                rank.first_not_at_start = part.first_not_at_start;
                rank.first_inside_word = part.first_inside_word;
            }
            rank.non_prefix_words += part.non_prefix_words;
            rank.non_whole_words += part.non_whole_words;
            rank.non_word_starts += part.non_word_starts;
            rank.gaps += part.gaps;
        }
        Some(rank)
    }

    /// Best rank for a single nonempty, folded word.
    fn match_word(
        &self,
        query_chars: &[char],
        positions: &mut Vec<usize>,
        mode: WordMatch,
    ) -> Option<MatchRank> {
        let m = query_chars.len();
        let n = self.chars.len();
        if m > n {
            return None;
        }
        let mut first_prefix = None;
        let whole_start = self
            .chars
            .windows(m)
            .enumerate()
            .position(|(start, chars)| {
                if !self.word_starts[start] || chars != query_chars {
                    return false;
                }
                first_prefix.get_or_insert(start);
                start + m == n || !self.chars[start + m].is_alphanumeric()
            });
        if let Some((start, is_whole)) = whole_start
            .map(|start| (start, true))
            .or_else(|| first_prefix.map(|start| (start, false)))
        {
            positions.extend(start..start + m);
            return Some(MatchRank {
                non_whole_words: usize::from(!is_whole),
                first_not_at_start: start != 0,
                non_word_starts: self.word_starts[start..start + m]
                    .iter()
                    .filter(|&&start| !start)
                    .count(),
                ..MatchRank::default()
            });
        }

        // Keep only the winning predecessor at each matching position.
        let mut links = Vec::new();
        let mut prev = vec![None; n];
        for (j, &ch) in self.chars.iter().enumerate() {
            if ch == query_chars[0] {
                let rank = MatchRank {
                    non_prefix_words: 1,
                    non_whole_words: 1,
                    first_not_at_start: true,
                    non_word_starts: usize::from(!self.word_starts[j]),
                    first_inside_word: !self.word_starts[j],
                    gaps: 0,
                };
                prev[j] = Some((rank, links.len()));
                links.push((j, None));
            }
        }

        for &qch in &query_chars[1..] {
            // Advancing one column adds the same gap to every older path.
            let mut best: Option<(MatchRank, usize)> = None;
            for (j, slot) in prev.iter_mut().enumerate() {
                let earlier = slot.take();
                if self.chars[j] == qch
                    && let Some((mut rank, parent)) = best
                {
                    rank.non_word_starts += usize::from(!self.word_starts[j]);
                    *slot = Some((rank, links.len()));
                    links.push((j, Some(parent)));
                }
                // Alias runs may skip separators, but never letters or numbers.
                if matches!(mode, WordMatch::Run) && self.chars[j].is_alphanumeric() {
                    best = None;
                } else if let Some((rank, _)) = &mut best {
                    rank.gaps += 1;
                }
                if let Some(candidate) = earlier
                    && best.is_none_or(|(rank, _)| candidate.0 < rank)
                {
                    best = Some(candidate);
                }
            }
        }

        let (rank, end) = prev.into_iter().flatten().min_by_key(|&(rank, _)| rank)?;
        let mut link = Some(end);
        while let Some(i) = link {
            let (position, parent) = links[i];
            positions.push(position);
            link = parent;
        }
        Some(rank)
    }
}

pub(super) struct Match {
    pub index: usize,
    pub marks: Vec<Range<usize>>,
}

pub(super) struct Items {
    pub entries: Vec<PickerItem>,
    keys: OnceLock<Vec<SearchKeys>>,
}

impl Items {
    pub fn new(items: Vec<PickerItem>) -> Self {
        Self {
            entries: items,
            keys: OnceLock::new(),
        }
    }

    pub fn all(&self) -> Vec<Match> {
        (0..self.entries.len())
            .map(|index| Match {
                index,
                marks: Vec::new(),
            })
            .collect()
    }

    pub fn search(&self, words: &[Vec<char>]) -> Vec<Match> {
        let keys = self
            .keys
            .get_or_init(|| self.entries.iter().map(SearchKeys::new).collect());
        let mut positions = Vec::new();
        let mut matched: Vec<_> = keys
            .iter()
            .enumerate()
            .filter_map(|(index, key)| {
                positions.clear();
                let label = key
                    .label
                    .match_words(words, &mut positions, WordMatch::Subsequence);
                let marks = label.map(|_| key.marks(&mut positions)).unwrap_or_default();
                let alias = key.alias.as_ref().and_then(|alias| {
                    positions.clear();
                    alias.match_words(words, &mut positions, WordMatch::Run)
                });
                let rank = label.into_iter().chain(alias).min()?;
                Some((rank, Match { index, marks }))
            })
            .collect();
        matched.sort_by_key(|(rank, _)| *rank);
        matched.into_iter().map(|(_, row)| row).collect()
    }
}

#[test]
fn query_words_fold_case_and_accents_and_split_at_spaces_underscores_and_double_colons() {
    let words = |query| {
        query_words(query)
            .into_iter()
            .map(|word| word.into_iter().collect::<String>())
            .collect::<Vec<_>>()
    };
    assert_eq!(words("dong cua so"), ["dong", "cua", "so"]);
    assert_eq!(words("  ĐÓNG   Cửa sổ "), ["dong", "cua", "so"]);
    assert_eq!(words("zoom "), ["zoom"]);
    assert_eq!(words("toggle_zoom"), ["toggle", "zoom"]);
    assert_eq!(words("yard::toggle_zoom"), ["yard", "toggle", "zoom"]);
    assert_eq!(words("yard::ToggleZoom"), ["yard", "togglezoom"]);
    for blank in ["", " ", "   ", "::", "_", " :: _ "] {
        assert!(words(blank).is_empty(), "{blank:?}");
    }
}
