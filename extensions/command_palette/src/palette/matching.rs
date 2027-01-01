use yard_i18n::search_key;

/// Turns a GPUI action name such as `yard::ToggleZoom` into its readable
/// palette label, such as `yard: toggle zoom`.
pub fn humanize_action_name(name: &str) -> String {
    let mut parts = Vec::new();
    for segment in name.split("::") {
        let mut words = Vec::new();
        for piece in segment.split('_').filter(|piece| !piece.is_empty()) {
            words.push(split_camel_words(piece));
        }
        parts.push(words.join(" "));
    }
    parts.join(": ")
}

fn split_camel_words(piece: &str) -> String {
    let chars: Vec<char> = piece.chars().collect();
    let mut out = String::with_capacity(piece.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_uppercase() {
            let prev_upper = index > 0 && chars[index - 1].is_uppercase();
            let next_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
            let next_upper = chars.get(index + 1).is_some_and(|next| next.is_uppercase());
            if index > 0 && (!prev_upper || next_lower) {
                out.push(' ');
            }
            if next_upper || (prev_upper && !next_lower) {
                out.push(ch);
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Smaller ranks win. A contiguous word prefix outranks a subsequence
/// even when the latter hits more word starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct MatchRank {
    non_prefix_words: usize,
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

impl Candidate {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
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

pub(super) fn query_words(query: &str) -> Vec<String> {
    search_key(&query.replace("::", " ").replace('_', " "))
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn query_chars(query: &str) -> Vec<Vec<char>> {
    query_words(query)
        .iter()
        .map(|word| word.chars().collect())
        .collect()
}

pub(super) struct SearchKeys {
    label: Candidate,
    english: Option<Candidate>,
}

impl SearchKeys {
    pub(super) fn new(label: &str, action_name: &str) -> Self {
        let label = search_key(label);
        let english = search_key(&humanize_action_name(action_name));
        Self {
            label: Candidate::new(&label),
            english: (english != label).then(|| Candidate::new(&english)),
        }
    }

    fn rank(&self, words: &[Vec<char>]) -> Option<MatchRank> {
        std::iter::once(&self.label)
            .chain(&self.english)
            .filter_map(|candidate| candidate.match_words(words))
            .min()
    }
}

impl Candidate {
    fn match_words(&self, words: &[Vec<char>]) -> Option<MatchRank> {
        let mut rank = MatchRank::default();
        for (index, word) in words.iter().enumerate() {
            let part = self.match_word(word)?;
            if index == 0 {
                rank.first_inside_word = part.first_inside_word;
            }
            rank.non_prefix_words += part.non_prefix_words;
            rank.non_word_starts += part.non_word_starts;
            rank.gaps += part.gaps;
        }
        Some(rank)
    }

    /// Best subsequence rank for a single nonempty, folded word.
    fn match_word(&self, query_chars: &[char]) -> Option<MatchRank> {
        let m = query_chars.len();
        let n = self.chars.len();
        if m > n {
            return None;
        }
        if let Some(start) = self
            .chars
            .windows(m)
            .zip(&self.word_starts)
            .position(|(chars, &start)| start && chars == query_chars)
        {
            return Some(MatchRank {
                non_word_starts: self.word_starts[start..start + m]
                    .iter()
                    .filter(|&&start| !start)
                    .count(),
                ..MatchRank::default()
            });
        }

        let mut prev: Vec<Option<MatchRank>> = self
            .chars
            .iter()
            .zip(&self.word_starts)
            .map(|(&ch, &word_start)| {
                (ch == query_chars[0]).then_some(MatchRank {
                    non_prefix_words: 1,
                    non_word_starts: usize::from(!word_start),
                    first_inside_word: !word_start,
                    gaps: 0,
                })
            })
            .collect();

        for (qi, &qch) in query_chars.iter().enumerate().skip(1) {
            let mut curr = vec![None; n];
            for (j, slot) in curr.iter_mut().enumerate().skip(qi) {
                if self.chars[j] != qch {
                    continue;
                }
                let penalty = usize::from(!self.word_starts[j]);
                let mut best: Option<MatchRank> = None;
                for (prev_j, prev_rank) in prev[..j].iter().enumerate() {
                    let Some(rank) = prev_rank else {
                        continue;
                    };
                    let candidate_rank = MatchRank {
                        non_word_starts: rank.non_word_starts + penalty,
                        gaps: rank.gaps + (j - prev_j - 1),
                        ..*rank
                    };
                    if best.is_none_or(|current| candidate_rank < current) {
                        best = Some(candidate_rank);
                    }
                }
                *slot = best;
            }
            prev = curr;
        }

        prev.into_iter().flatten().min()
    }
}

/// Each word must match the same name. A command appears only once, at
/// the better rank of its localized label and its English action name.
pub(super) fn rank_commands(query: &str, keys: &[SearchKeys], labels: &[&str]) -> Vec<usize> {
    let words = query_chars(query);
    let mut matched: Vec<_> = keys
        .iter()
        .enumerate()
        .filter_map(|(index, key)| key.rank(&words).map(|rank| (rank, index)))
        .collect();
    matched.sort_by_key(|&(rank, index)| (rank, labels[index]));
    matched.into_iter().map(|(_, index)| index).collect()
}

#[cfg(test)]
pub(super) fn match_query(query: &str, candidate: &str) -> Option<MatchRank> {
    let words = query_chars(query);
    Candidate::new(&search_key(candidate)).match_words(&words)
}

#[cfg(test)]
pub(super) fn rank_candidates(query: &str, names: &[&str]) -> Vec<usize> {
    let keys: Vec<_> = names
        .iter()
        .map(|name| SearchKeys {
            label: Candidate::new(&search_key(name)),
            english: None,
        })
        .collect();
    rank_commands(query, &keys, names)
}
