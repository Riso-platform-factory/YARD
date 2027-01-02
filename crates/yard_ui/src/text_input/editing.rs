//! The text, selection, IME composition, and undo history of a text input.
//! Pure state: nothing here knows about windows or layout.

#[cfg(any(test, feature = "test-support"))]
use std::cell::Cell;
use std::{
    cell::OnceCell,
    ops::Range,
    time::{Duration, Instant},
};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// A pause in typing or deleting starts a new undo entry.
const EDIT_PAUSE: Duration = Duration::from_secs(1);

pub(crate) enum LineMode {
    SingleLine,
    MultiLine,
}

pub(crate) struct Normalized {
    pub text: String,
    pub selected: Option<Range<usize>>,
    removed: usize,
}

impl Normalized {
    /// An empty replacement deletes the selection. A filtered-out insertion leaves it alone.
    pub fn into_edit(self) -> Option<String> {
        (self.removed == 0 || !self.text.is_empty()).then_some(self.text)
    }
}

impl LineMode {
    /// Map the IME's UTF-16 selection to bytes as text enters the field.
    /// A position inside CRLF lands after the line break.
    pub fn normalize(&self, text: &str, selected: Option<Range<usize>>) -> Normalized {
        let (newline, tab) = match self {
            Self::SingleLine => (' ', " "),
            Self::MultiLine => ('\n', "    "),
        };
        let mut output = String::with_capacity(text.len());
        let mut removed = 0;
        let mut utf16 = 0;
        let (mut start, mut end) = (None, None);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if let Some(range) = &selected {
                if start.is_none() && utf16 >= range.start {
                    start = Some(output.len());
                }
                if end.is_none() && utf16 >= range.end {
                    end = Some(output.len());
                }
            }
            utf16 += c.len_utf16();
            match c {
                '\r' => {
                    if chars.next_if_eq(&'\n').is_some() {
                        utf16 += 1;
                    }
                    output.push(newline);
                }
                '\n' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                    output.push(newline)
                }
                '\t' => output.push_str(tab),
                c if c.is_control() || c == '\u{feff}' => removed += 1,
                c => output.push(c),
            }
        }
        if removed != 0 {
            tracing::trace!(removed, "removed control characters");
        }
        let selected = selected.map(|_| {
            let start = start.unwrap_or(output.len());
            start..end.unwrap_or(output.len()).max(start)
        });
        Normalized {
            text: output,
            selected,
            removed,
        }
    }
}

/// Where an edit came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    /// One typed character. Characters typed one after another without a
    /// pause are undone together.
    Typing,
    /// Typed text that starts a new undo entry, which the typing after it
    /// joins: a space after a word, so that undo removes a word at a time.
    TypingStart,
    /// One character typed by the input method over an explicit range keeps
    /// typing's undo grouping without opening completion.
    RangedTyping,
    /// A space typed over an explicit range in `TextArea` starts the next
    /// word's undo entry without opening completion.
    RangedTypingStart,
    /// One Backspace or Delete at a collapsed caret.
    Deleting(Direction),
    /// A word, line or selection deleted by key.
    DeleteRange,
    /// An IME commit or an empty input at the selection.
    Input,
    /// Paste, cut, spelling, completion insertion, screen-reader edits, limit trimming,
    /// newlines and multi-character input outside composition never open completion.
    Other,
}

impl Edit {
    pub(crate) fn opens_completion(self) -> bool {
        matches!(
            self,
            Self::Typing | Self::TypingStart | Self::Deleting(_) | Self::DeleteRange | Self::Input
        )
    }

    fn undo_group(self) -> Self {
        match self {
            Self::RangedTyping => Self::Typing,
            Self::RangedTypingStart => Self::TypingStart,
            Self::DeleteRange | Self::Input => Self::Other,
            edit => edit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Backward,
    Forward,
}

#[derive(Clone, Copy)]
pub(crate) enum Deletion {
    Grapheme(Direction),
    Word(Direction),
    LineStart,
    LineEnd,
    TextEdge(Direction),
}

/// How much undo history to keep. The oldest entries are dropped first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HistoryLimit {
    /// The most entries kept.
    pub(crate) entries: usize,
    /// The most text kept in all entries together, in bytes.
    pub(crate) bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Selection,
}

impl Snapshot {
    fn new(text: String, mut selection: Selection) -> Self {
        // Undo restores the selected range and direction, never a pointer drag.
        selection.mode = SelectMode::Character;
        Self { text, selection }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    // In order of preference at a boundary, highest last.
    Space,
    Punctuation,
    Word,
}

pub(crate) fn class(grapheme: &str) -> Class {
    // A grapheme is classified by its first character, so a letter with
    // combining marks is a word character.
    match grapheme.chars().next() {
        Some(c) if c.is_whitespace() => Class::Space,
        Some(c) if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Punctuation,
    }
}

fn word_deletion_len<'a>(graphemes: impl Iterator<Item = &'a str>, direction: Direction) -> usize {
    let mut graphemes = graphemes.peekable();
    let newline = graphemes.next_if(|g| g.ends_with('\n'));
    let mut bytes = newline.map_or(0, str::len);
    if newline.is_some() && direction == Direction::Backward {
        return bytes;
    }

    let mut line = graphemes.take_while(|g| !g.ends_with('\n')).peekable();
    let mut spaces = 0;
    while let Some(space) = line.next_if(|g| class(g) == Class::Space) {
        bytes += space.len();
        spaces += 1;
    }
    if newline.is_none()
        && spaces < 2
        && let Some(first) = line.next()
    {
        let kind = class(first);
        bytes += first.len();
        bytes += line
            .take_while(|g| class(g) == kind)
            .map(str::len)
            .sum::<usize>();
    }
    bytes
}

/// The byte offset of the UTF-16 offset `offset` in `text`, clamped to its end.
fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (index, c) in text.char_indices() {
        if utf16 >= offset {
            return index;
        }
        utf16 += c.len_utf16();
    }
    text.len()
}

/// A drag keeps the whole unit selected on mouse down, even when it reverses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum SelectMode {
    #[default]
    Character,
    Word(Range<usize>),
    Line(Range<usize>),
}

/// The ordered byte range, its direction, and the caret's row at a soft wrap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    range: Range<usize>,
    reversed: bool,
    upstream: bool,
    mode: SelectMode,
}

impl Selection {
    pub(crate) fn anchor(&self) -> usize {
        if self.reversed {
            self.range.end
        } else {
            self.range.start
        }
    }

    pub(crate) fn upstream(&self) -> bool {
        self.upstream
    }
    pub(crate) fn set_upstream(&mut self, upstream: bool) {
        self.upstream = upstream;
    }

    pub(crate) fn selection(&self) -> Range<usize> {
        self.range.clone()
    }
    pub(crate) fn reversed(&self) -> bool {
        self.reversed
    }
    pub(crate) fn cursor(&self) -> usize {
        if self.reversed {
            self.range.start
        } else {
            self.range.end
        }
    }

    pub(crate) fn move_to(&mut self, offset: usize) {
        self.select(offset..offset);
    }
    /// Moves the cursor and keeps the other end of the selection.
    pub(crate) fn select_to(&mut self, offset: usize) {
        self.mode = SelectMode::Character;
        if self.reversed {
            self.range.start = offset;
        } else {
            self.range.end = offset;
        }
        if self.range.end < self.range.start {
            self.reversed = !self.reversed;
            self.range = self.range.end..self.range.start;
        }
    }
    pub(crate) fn select(&mut self, range: Range<usize>) {
        self.range = range;
        self.reversed = false;
        self.mode = SelectMode::Character;
    }

    pub(crate) fn begin(
        &mut self,
        offset: usize,
        clicks: usize,
        word: impl FnOnce() -> Range<usize>,
        line: impl FnOnce() -> Range<usize>,
    ) {
        tracing::trace!(clicks, "starting pointer selection");
        match clicks {
            0 | 1 => self.move_to(offset),
            2 => {
                self.select(word());
                self.mode = SelectMode::Word(self.range.clone());
            }
            _ => {
                self.select(line());
                self.mode = SelectMode::Line(self.range.clone());
            }
        }
    }

    pub(crate) fn extend(
        &mut self,
        offset: usize,
        word: impl FnOnce() -> Range<usize>,
        line: impl FnOnce() -> Range<usize>,
    ) {
        tracing::trace!("extending pointer selection");
        let (origin, target) = match &self.mode {
            SelectMode::Character => return self.select_to(offset),
            SelectMode::Word(origin) => (origin, word()),
            SelectMode::Line(origin) => (origin, line()),
        };
        self.reversed = target.start < origin.start;
        self.range = origin.start.min(target.start)..origin.end.max(target.end);
    }
}

/// Grapheme and word boundaries shared by editable and selectable text.
pub(crate) struct Boundaries<'a> {
    text: &'a str,
    #[cfg(any(test, feature = "test-support"))]
    scanned: Option<&'a Cell<usize>>,
    cache: Option<&'a OnceCell<Vec<usize>>>,
    #[cfg(any(test, feature = "test-support"))]
    indexed: Option<&'a Cell<usize>>,
}

impl<'a> Boundaries<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            #[cfg(any(test, feature = "test-support"))]
            scanned: None,
            cache: None,
            #[cfg(any(test, feature = "test-support"))]
            indexed: None,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.text.len()
    }

    fn cached(&self) -> Option<&[usize]> {
        self.cache.map(|cache| {
            cache
                .get_or_init(|| {
                    #[cfg(any(test, feature = "test-support"))]
                    if let Some(indexed) = self.indexed {
                        indexed.set(indexed.get() + self.text.len());
                    }
                    self.text
                        .grapheme_indices(true)
                        .map(|(at, _)| at)
                        .chain([self.text.len()])
                        .collect()
                })
                .as_slice()
        })
    }

    /// The character boundary at or before `offset`.
    fn char_floor(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Counts the bytes between `from` and `to`, plus the characters on either
    /// side that the rules read. This is an estimate: the cursor does not
    /// report what it reads.
    #[inline]
    fn scanned(&self, _from: usize, _to: usize) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(scanned) = self.scanned {
            scanned.set(scanned.get() + _from.abs_diff(_to) + 8);
        }
    }

    pub(crate) fn grapheme_boundary(&self, offset: usize) -> usize {
        if let Some(points) = self.cached() {
            let i = points.partition_point(|at| *at <= offset.min(self.text.len()));
            return points[i.saturating_sub(1)];
        }
        if offset >= self.text.len() {
            return self.text.len();
        }
        let at = self.char_floor(offset);
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        let boundary = match cursor.is_boundary(self.text, 0) {
            Ok(true) => at,
            _ => cursor
                .prev_boundary(self.text, 0)
                .ok()
                .flatten()
                .unwrap_or(0),
        };
        self.scanned(offset, boundary);
        boundary
    }

    pub(crate) fn previous_grapheme(&self, offset: usize) -> usize {
        if let Some(points) = self.cached() {
            let i = points.partition_point(|at| *at < offset.min(self.text.len()));
            return points[i.saturating_sub(1)];
        }
        // Past the end, the last grapheme start is the previous one.
        let offset = offset.min(self.text.len());
        let at = self.char_floor(offset);
        if at < offset && self.grapheme_boundary(at) == at {
            return at;
        }
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        let previous = cursor
            .prev_boundary(self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(0);
        self.scanned(offset, previous);
        previous
    }
    pub(crate) fn next_grapheme(&self, offset: usize) -> usize {
        if let Some(points) = self.cached() {
            let i = points.partition_point(|at| *at <= offset);
            return points.get(i).copied().unwrap_or(self.text.len());
        }
        if offset >= self.text.len() {
            return self.text.len();
        }
        let at = self.char_floor(offset);
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        let next = cursor
            .next_boundary(self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(self.text.len());
        self.scanned(offset, next);
        next
    }
    /// The start of the word before `offset`, skipping spaces first.
    pub(crate) fn previous_word(&self, offset: usize) -> usize {
        let mut graphemes = self.text[..offset].grapheme_indices(true).rev().peekable();
        let mut start = offset;
        while let Some((index, _)) = graphemes.next_if(|(_, g)| class(g) == Class::Space) {
            start = index;
        }
        if let Some((index, first)) = graphemes.next() {
            start = index;
            let kind = class(first);
            while let Some((index, _)) = graphemes.next_if(|(_, g)| class(g) == kind) {
                start = index;
            }
        }
        start
    }
    /// The end of the word after `offset`, skipping spaces first.
    pub(crate) fn next_word(&self, offset: usize) -> usize {
        let mut graphemes = self.text[offset..].grapheme_indices(true).peekable();
        let mut end = offset;
        while let Some((index, g)) = graphemes.next_if(|(_, g)| class(g) == Class::Space) {
            end = offset + index + g.len();
        }
        if let Some((index, first)) = graphemes.next() {
            end = offset + index + first.len();
            let kind = class(first);
            while let Some((index, g)) = graphemes.next_if(|(_, g)| class(g) == kind) {
                end = offset + index + g.len();
            }
        }
        end
    }
    /// The word, run of spaces, or run of punctuation around `offset`.
    pub(crate) fn word_at(&self, offset: usize) -> Range<usize> {
        let left = self.text[..offset].graphemes(true).next_back().map(class);
        let right = self.text[offset..].graphemes(true).next().map(class);
        let Some(kind) = left.max(right) else {
            return 0..0;
        };
        let start = self.text[..offset]
            .grapheme_indices(true)
            .rev()
            .take_while(|(_, g)| class(g) == kind)
            .last()
            .map_or(offset, |(index, _)| index);
        let end = self.text[offset..]
            .grapheme_indices(true)
            .take_while(|(_, g)| class(g) == kind)
            .last()
            .map_or(offset, |(index, g)| offset + index + g.len());
        start..end
    }
}

/// Ranges and offsets are bytes. Native input methods may place their
/// selection inside a grapheme; keyboard and mouse movement use its boundaries.
pub(crate) struct Editing {
    text: String,
    graphemes: OnceCell<Vec<usize>>,
    selection: Selection,
    /// Text the IME is still composing.
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The edit, resulting caret, and time of the last groupable change.
    last_edit: Option<(Edit, usize, Instant)>,
    /// The state before the IME composition began. It becomes the undo entry
    /// when the composition is committed.
    composition: Option<Snapshot>,
    /// The bound on the history, if any.
    limit: Option<HistoryLimit>,
    /// The text kept by the undo and redo entries together, in bytes.
    history_bytes: usize,
    /// The bytes grapheme boundary work has examined, for the text area's
    /// work counters.
    #[cfg(any(test, feature = "test-support"))]
    grapheme_scanned: Cell<usize>,
    #[cfg(any(test, feature = "test-support"))]
    grapheme_indexed: Cell<usize>,
}

impl Editing {
    pub(crate) fn new() -> Self {
        Self {
            text: String::new(),
            graphemes: OnceCell::new(),
            selection: Selection::default(),
            marked: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            composition: None,
            limit: None,
            history_bytes: 0,
            #[cfg(any(test, feature = "test-support"))]
            grapheme_scanned: Cell::new(0),
            #[cfg(any(test, feature = "test-support"))]
            grapheme_indexed: Cell::new(0),
        }
    }

    /// An editing state whose undo history is bounded by `limit`.
    pub(crate) fn with_history_limit(limit: HistoryLimit) -> Self {
        Self {
            limit: Some(limit),
            ..Self::new()
        }
    }

    /// How many undo entries are kept.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub(crate) fn menu_items(&self, editable: bool, masked: bool) -> [bool; 6] {
        let history = editable && self.marked().is_none();
        let copy = !masked && !self.selection.range.is_empty();
        [
            history && !self.undo.is_empty(),
            history && !self.redo.is_empty(),
            editable && copy,
            copy,
            editable,
            !self.text.is_empty(),
        ]
    }

    /// The text kept by the undo and redo entries together, in bytes. The
    /// current value is not counted.
    pub(crate) fn history_bytes(&self) -> usize {
        self.history_bytes
    }

    pub(crate) fn upstream(&self) -> bool {
        self.selection.upstream()
    }
    pub(crate) fn set_upstream(&mut self, upstream: bool) {
        self.selection.set_upstream(upstream);
    }
    pub(crate) fn committed_text(&self) -> &str {
        self.composition
            .as_ref()
            .map_or(self.text(), |before| before.text.as_str())
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }
    pub(crate) fn selection(&self) -> Range<usize> {
        self.selection.selection()
    }
    pub(crate) fn reversed(&self) -> bool {
        self.selection.reversed()
    }
    pub(crate) fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// A commit must end the composition even if filtering removes all of it.
    pub(crate) fn input_edit(
        &self,
        raw: &str,
        range: Option<&Range<usize>>,
        mode: LineMode,
    ) -> Option<(String, Edit)> {
        let normalized = mode.normalize(raw, None);
        if self.marked.is_some() {
            return Some((normalized.text, Edit::Input));
        }
        let text = normalized.into_edit()?;
        if range.is_none() && text.is_empty() {
            return Some((text, Edit::Input));
        }
        // Preserve single-line undo grouping for line breaks. A space starts
        // a new undo entry only in TextArea pending #193.
        let typed = match mode {
            LineMode::SingleLine => raw,
            LineMode::MultiLine => &text,
        };
        let mut graphemes = typed.graphemes(true);
        let Some(single) = graphemes
            .next()
            .filter(|g| *g != "\n" && graphemes.next().is_none())
        else {
            return Some((text, Edit::Other));
        };
        let starts_word =
            matches!(mode, LineMode::MultiLine) && single.chars().all(char::is_whitespace);
        let edit = match (range, starts_word) {
            (None, false) => Edit::Typing,
            (None, true) => Edit::TypingStart,
            (Some(_), false) => Edit::RangedTyping,
            (Some(_), true) => Edit::RangedTypingStart,
        };
        Some((text, edit))
    }

    pub(crate) fn replacement_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or_else(|| self.marked())
            .unwrap_or_else(|| self.selection())
    }

    /// Only marked-text updates use offsets relative to the mark. The range
    /// may extend through the rest of the value, beyond the marked text.
    pub(crate) fn composition_range(
        &self,
        range_utf16: Option<Range<usize>>,
        from_utf16: impl FnOnce(&Range<usize>) -> Range<usize>,
    ) -> Range<usize> {
        let Some(range) = range_utf16 else {
            return self.replacement_range(None);
        };
        let Some(marked) = &self.marked else {
            return from_utf16(&range);
        };
        let offset = |n| marked.start + utf16_to_byte(&self.text[marked.start..], n);
        offset(range.start)..offset(range.end)
    }

    pub(crate) fn is_empty_edit(&self, range: &Range<usize>, text: &str) -> bool {
        self.marked.is_none() && range.is_empty() && text.is_empty()
    }
    pub(crate) fn cursor(&self) -> usize {
        self.selection.cursor()
    }
    pub(crate) fn anchor(&self) -> usize {
        self.selection.anchor()
    }

    pub(crate) fn change_selection<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> (bool, R) {
        // Direction and affinity can move the caret and IME anchor without changing the range.
        let state = |editing: &Self| (editing.selection(), editing.reversed(), editing.upstream());
        let before = state(self);
        let result = change(self);
        (state(self) != before, result)
    }

    /// Replaces everything and forgets the undo history.
    pub(crate) fn set_text(&mut self, text: String) {
        let end = text.len();
        *self = Self {
            limit: self.limit,
            #[cfg(any(test, feature = "test-support"))]
            grapheme_scanned: Cell::new(self.grapheme_scanned.get()),
            #[cfg(any(test, feature = "test-support"))]
            grapheme_indexed: Cell::new(self.grapheme_indexed.get()),
            ..Self::new()
        };
        self.text = text;
        self.selection.move_to(end);
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::new(self.text.clone(), self.selection.clone())
    }

    pub(crate) fn boundaries(&self) -> Boundaries<'_> {
        Boundaries {
            #[cfg(any(test, feature = "test-support"))]
            scanned: Some(&self.grapheme_scanned),
            cache: Some(&self.graphemes),
            #[cfg(any(test, feature = "test-support"))]
            indexed: Some(&self.grapheme_indexed),
            ..Boundaries::new(&self.text)
        }
    }

    /// Bytes segmented to build revision indexes.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn grapheme_index_bytes_scanned(&self) -> usize {
        self.grapheme_indexed.get()
    }

    /// Bytes examined by uncached cursor traversal, estimated by `scanned`.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn grapheme_bytes_scanned(&self) -> usize {
        self.grapheme_scanned.get()
    }

    pub(crate) fn grapheme_boundary(&self, offset: usize) -> usize {
        self.boundaries().grapheme_boundary(offset)
    }
    pub(crate) fn previous_grapheme(&self, offset: usize) -> usize {
        self.boundaries().previous_grapheme(offset)
    }
    pub(crate) fn next_grapheme(&self, offset: usize) -> usize {
        self.boundaries().next_grapheme(offset)
    }
    pub(crate) fn previous_word(&self, offset: usize) -> usize {
        self.boundaries().previous_word(offset)
    }
    pub(crate) fn next_word(&self, offset: usize) -> usize {
        self.boundaries().next_word(offset)
    }

    // Leave the selection and its affinity intact for the undo snapshot.
    pub(crate) fn deletion(&self, what: Deletion) -> Option<(Range<usize>, Edit)> {
        use Direction::{Backward, Forward};

        let bounds = Boundaries::new(&self.text);
        let selection = self.selection();
        let start = bounds.grapheme_boundary(selection.start);
        let mut end = bounds.grapheme_boundary(selection.end);
        if end < selection.end {
            end = bounds.next_grapheme(end);
        }
        if !selection.is_empty() {
            return Some((start..end, Edit::DeleteRange));
        }

        let edit = match what {
            Deletion::Grapheme(direction) => Edit::Deleting(direction),
            _ => Edit::DeleteRange,
        };
        let range = match what {
            Deletion::Grapheme(Backward) => bounds.previous_grapheme(end)..end,
            Deletion::Grapheme(Forward) => start..bounds.next_grapheme(start),
            Deletion::Word(Backward) => {
                let len = word_deletion_len(self.text[..end].graphemes(true).rev(), Backward);
                end - len..end
            }
            Deletion::Word(Forward) => {
                let len = word_deletion_len(self.text[start..].graphemes(true), Forward);
                start..start + len
            }
            Deletion::LineStart => match self.text[..end].rfind('\n') {
                Some(i) if i + 1 == end => bounds.previous_grapheme(end)..end,
                Some(i) => i + 1..end,
                None => 0..end,
            },
            Deletion::LineEnd => match self.text[start..].find('\n') {
                Some(i) => {
                    let break_start =
                        start + i - usize::from(self.text[start..start + i].ends_with('\r'));
                    if break_start == start {
                        start..bounds.next_grapheme(start)
                    } else {
                        start..break_start
                    }
                }
                None => start..self.text.len(),
            },
            Deletion::TextEdge(Backward) => 0..end,
            Deletion::TextEdge(Forward) => start..self.text.len(),
        };
        (!range.is_empty()).then_some((range, edit))
    }

    #[cfg(test)]
    fn word_at(&self, offset: usize) -> Range<usize> {
        self.boundaries().word_at(offset)
    }
    // UTF-16, which the platform's input methods count in

    pub(crate) fn offset_from_utf16(&self, offset: usize) -> usize {
        utf16_to_byte(&self.text, offset)
    }
    pub(crate) fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .chars()
            .map(char::len_utf16)
            .sum()
    }
    pub(crate) fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
    pub(crate) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub(crate) fn move_to(&mut self, offset: usize) {
        self.selection.move_to(self.grapheme_boundary(offset));
        self.last_edit = None;
    }

    pub(crate) fn select_to(&mut self, offset: usize) {
        self.selection.select_to(self.grapheme_boundary(offset));
        self.last_edit = None;
    }

    pub(crate) fn select(&mut self, range: Range<usize>) {
        self.selection.select(range);
        self.last_edit = None;
    }

    /// Hit testing has already snapped the pointer to a grapheme boundary.
    pub(crate) fn pointer_selection(&mut self) -> (&mut Selection, Boundaries<'_>) {
        self.last_edit = None;
        (&mut self.selection, Boundaries::new(&self.text))
    }

    // Editing

    fn push_undo(&mut self, before: Snapshot) {
        if before.text != self.text {
            self.record(before);
        }
    }

    /// Makes `before` the newest undo entry and forgets what could be redone.
    fn record(&mut self, before: Snapshot) {
        self.history_bytes += before.text.len();
        self.undo.push(before);
        self.clear_redo();
        self.trim_history();
    }

    fn clear_redo(&mut self) {
        self.history_bytes -= self.redo.iter().map(|s| s.text.len()).sum::<usize>();
        self.redo.clear();
    }

    /// Drops the oldest entries beyond the limit: undo entries first, then
    /// the redo entries furthest from the current state. What is left can
    /// still be undone and redone in order.
    fn trim_history(&mut self) {
        let Some(limit) = self.limit else {
            return;
        };
        let mut dropped = 0;
        while dropped < self.undo.len()
            && (self.undo.len() - dropped > limit.entries || self.history_bytes > limit.bytes)
        {
            self.history_bytes -= self.undo[dropped].text.len();
            dropped += 1;
        }
        self.undo.drain(..dropped);
        let mut dropped = 0;
        while dropped < self.redo.len()
            && (self.redo.len() - dropped > limit.entries || self.history_bytes > limit.bytes)
        {
            self.history_bytes -= self.redo[dropped].text.len();
            dropped += 1;
        }
        self.redo.drain(..dropped);
    }

    /// Ends an IME composition, making it one undo entry.
    fn end_composition(&mut self) {
        self.marked = None;
        if let Some(before) = self.composition.take() {
            self.push_undo(before);
        }
    }

    /// Replaces `range`, or else the composing text, or else the selection.
    /// The cursor ends up after the new text. Returns whether the text changed.
    pub(crate) fn replace(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        edit: Edit,
    ) -> bool {
        let composing = self.marked.is_some();
        let range = self.replacement_range(range);
        if range.is_empty() && new_text.is_empty() {
            if composing {
                self.end_composition();
            }
            return false;
        }
        let changed = self.text[range.clone()] != *new_text;
        let edit = edit.undo_group();
        let now = Instant::now();
        let joins = !composing
            && self.last_edit.is_some_and(|(previous, cursor, at)| {
                if previous != edit || now.duration_since(at) >= EDIT_PAUSE {
                    return false;
                }
                match edit {
                    Edit::Typing => range.is_empty() && range.start == cursor,
                    Edit::Deleting(Direction::Backward) => {
                        new_text.is_empty() && range.end == cursor
                    }
                    Edit::Deleting(Direction::Forward) => {
                        new_text.is_empty() && range.start == cursor
                    }
                    _ => false,
                }
            });
        // Joining the previous edit needs no copy of the value.
        let before = (!composing && !joins && changed).then(|| self.snapshot());
        self.graphemes.take();
        self.text.replace_range(range.clone(), new_text);
        let cursor = range.start + new_text.len();
        self.selection.move_to(cursor);
        if composing {
            self.end_composition();
        } else if let Some(before) = before {
            self.record(before);
        } else if changed {
            self.clear_redo();
        }
        self.last_edit = match edit {
            _ if composing => None,
            Edit::Typing if new_text.chars().any(char::is_whitespace) => None,
            Edit::Typing | Edit::TypingStart => Some((Edit::Typing, cursor, now)),
            Edit::Deleting(_) if new_text.is_empty() => Some((edit, cursor, now)),
            _ => None,
        };
        changed
    }

    #[cfg(test)]
    pub(crate) fn compose(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        selected: Option<Range<usize>>,
    ) {
        let selected = selected.map(|selected| {
            utf16_to_byte(new_text, selected.start)..utf16_to_byte(new_text, selected.end)
        });
        self.compose_bytes(range, new_text, selected);
    }

    /// The replacement and the selection inside the normalized text are byte ranges.
    pub(crate) fn compose_bytes(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        selected: Option<Range<usize>>,
    ) {
        if self.composition.is_none() {
            self.composition = Some(self.snapshot());
        }
        let range = self.replacement_range(range);
        self.graphemes.take();
        self.text.replace_range(range.clone(), new_text);
        let end = range.start + new_text.len();
        self.selection.select(match selected {
            Some(selected) => {
                let start = range.start + selected.start.min(new_text.len());
                start..(range.start + selected.end.min(new_text.len())).max(start)
            }
            None => end..end,
        });
        self.last_edit = None;
        if new_text.is_empty() {
            self.end_composition();
        } else {
            self.marked = Some(range.start..end);
        }
    }

    /// Deletes a selection while retaining the composition's undo snapshot.
    pub(crate) fn delete_from_composition(&mut self, range: Range<usize>) {
        let shift = |offset: usize| offset - offset.saturating_sub(range.start).min(range.len());
        self.marked = self
            .marked
            .take()
            .map(|marked| shift(marked.start)..shift(marked.end));
        let cursor = range.start;
        self.graphemes.take();
        self.text.replace_range(range, "");
        self.move_to(cursor);
    }

    /// Restores the state before composition without adding an undo entry.
    pub(crate) fn cancel_composition(&mut self) -> bool {
        let Some(before) = self.composition.take() else {
            return false;
        };
        let changed = self.text != before.text;
        self.graphemes.take();
        self.text = before.text;
        self.selection = before.selection;
        self.marked = None;
        changed
    }

    /// Keeps the composing text as it is and ends the composition.
    pub(crate) fn unmark(&mut self) {
        self.end_composition();
    }

    pub(crate) fn undo(&mut self) -> bool {
        self.swap_history(true)
    }
    pub(crate) fn redo(&mut self) -> bool {
        self.swap_history(false)
    }
    fn swap_history(&mut self, undo: bool) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some(target) = from.pop() else {
            return false;
        };
        self.graphemes.take();
        let current = Snapshot::new(
            std::mem::replace(&mut self.text, target.text),
            std::mem::replace(&mut self.selection, target.selection),
        );
        self.history_bytes = self.history_bytes - self.text.len() + current.text.len();
        to.push(current);
        self.last_edit = None;
        self.trim_history();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Editing {
        let mut editing = Editing::new();
        for grapheme in text.graphemes(true) {
            editing.replace(None, grapheme, Edit::Typing);
        }
        editing
    }

    #[test]
    fn grapheme_cursor_matches_the_original_scans_at_every_byte_offset() {
        let cases = [
            ("ASCII", "abc"),
            ("empty", ""),
            ("combining marks", "ae\u{0302}\u{0323}o\u{0301}"),
            ("emoji with ZWJ and skin tones", "a👩🏽‍💻👨🏻‍👩🏾‍👦🏿b"),
            ("even regional indicator run", "🇻🇳🇯🇵"),
            ("odd regional indicator run", "🇻🇳🇯"),
            ("Hangul", "\u{1100}\u{1161}\u{11a8}\u{1102}\u{1161}한"),
            ("CRLF", "a\r\nb\r\n"),
            ("Devanagari conjuncts", "क्षत्रज्ञ"),
        ];
        let mut mismatches = Vec::new();
        for (case, text) in cases {
            let mut editing = Editing::new();
            editing.set_text(text.to_owned());

            for offset in 0..=text.len() + 2 {
                let starts = || text.grapheme_indices(true).map(|(start, _)| start);
                let boundary = if offset >= text.len() {
                    text.len()
                } else {
                    starts()
                        .take_while(|start| *start <= offset)
                        .last()
                        .unwrap_or(0)
                };
                let previous = starts()
                    .take_while(|start| *start < offset)
                    .last()
                    .unwrap_or(0);
                let next = starts().find(|start| *start > offset).unwrap_or(text.len());

                for (operation, actual, expected) in [
                    (
                        "grapheme_boundary",
                        editing.grapheme_boundary(offset),
                        boundary,
                    ),
                    (
                        "previous_grapheme",
                        editing.previous_grapheme(offset),
                        previous,
                    ),
                    ("next_grapheme", editing.next_grapheme(offset), next),
                ] {
                    if actual != expected {
                        mismatches.push(format!(
                            "{case}: {operation}({offset}) returned {actual}, expected {expected}"
                        ));
                    }
                }
            }
        }

        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }

    #[test]
    fn graphemes_are_moved_over_and_deleted_whole() {
        // "ệ" written as e + two combining marks, then a flag (two scalars).
        let editing = typed("ae\u{0302}\u{0323}🇻🇳");
        let end = editing.text().len();
        let flag = editing.previous_grapheme(end);
        assert_eq!(&editing.text()[flag..], "🇻🇳");
        let e = editing.previous_grapheme(flag);
        assert_eq!(&editing.text()[e..flag], "e\u{0302}\u{0323}");
        assert_eq!(editing.previous_grapheme(e), 0);
        assert_eq!(editing.previous_grapheme(0), 0);
        assert_eq!(editing.next_grapheme(0), 1);
        assert_eq!(editing.next_grapheme(e), flag);
        assert_eq!(editing.next_grapheme(end), end);
    }

    #[test]
    fn deletion_widens_a_partial_selection_without_moving_it() {
        let mut editing = typed("ae\u{301}🇻🇳z");
        editing.select(2..8);
        for what in [
            Deletion::Grapheme(Direction::Forward),
            Deletion::Word(Direction::Backward),
            Deletion::LineStart,
            Deletion::LineEnd,
        ] {
            assert_eq!(editing.deletion(what), Some((1..12, Edit::DeleteRange)));
            assert_eq!(editing.selection(), 2..8);
        }
    }

    #[test]
    fn deletion_targets_and_undo_groups_at_a_caret() {
        use Deletion::{Grapheme, LineEnd, LineStart, Word};
        use Direction::{Backward, Forward};

        let mut editing = typed("ab\r\n  \r\ncd");
        for (cursor, what, range, edit) in [
            (4, Grapheme(Backward), 2..4, Edit::Deleting(Backward)),
            (2, Grapheme(Forward), 2..4, Edit::Deleting(Forward)),
            (4, Word(Backward), 2..4, Edit::DeleteRange),
            (2, Word(Forward), 2..6, Edit::DeleteRange),
            (6, Word(Backward), 4..6, Edit::DeleteRange),
            (8, LineStart, 6..8, Edit::DeleteRange),
            (10, LineStart, 8..10, Edit::DeleteRange),
            (1, LineEnd, 1..2, Edit::DeleteRange),
            (2, LineEnd, 2..4, Edit::DeleteRange),
            (4, LineEnd, 4..6, Edit::DeleteRange),
            (6, LineEnd, 6..8, Edit::DeleteRange),
            (8, LineEnd, 8..10, Edit::DeleteRange),
        ] {
            editing.move_to(cursor);
            assert_eq!(editing.deletion(what), Some((range, edit)));
            assert_eq!(editing.cursor(), cursor);
        }
        editing.move_to(10);
        assert_eq!(editing.deletion(Word(Forward)), None);
        assert_eq!(editing.deletion(LineEnd), None);
        assert_eq!(editing.cursor(), 10);
        editing.move_to(0);
        assert_eq!(editing.deletion(LineStart), None);

        let mut editing = typed("ab\n\n  cd");
        for (cursor, range) in [(2, 2..3), (3, 3..4)] {
            editing.move_to(cursor);
            assert_eq!(editing.deletion(LineEnd), Some((range, Edit::DeleteRange)));
            assert_eq!(editing.cursor(), cursor);
        }

        let empty = Editing::new();
        assert_eq!(empty.deletion(LineEnd), None);
    }

    #[test]
    fn deletion_from_inside_a_crlf_removes_only_the_line_break() {
        use Deletion::{Grapheme, LineEnd, LineStart, Word};
        use Direction::{Backward, Forward};

        let mut editing = typed("ab\r\ncd");
        editing.select(3..3);
        for (what, edit) in [
            (Grapheme(Backward), Edit::Deleting(Backward)),
            (Grapheme(Forward), Edit::Deleting(Forward)),
            (Word(Backward), Edit::DeleteRange),
            (Word(Forward), Edit::DeleteRange),
            (LineStart, Edit::DeleteRange),
            (LineEnd, Edit::DeleteRange),
        ] {
            assert_eq!(editing.deletion(what), Some((2..4, edit)));
            assert_eq!(editing.selection(), 3..3);
        }
    }

    #[test]
    fn word_deletion_from_inside_a_letter_keeps_the_adjacent_comma() {
        let mut editing = typed("a e\u{301},b");
        editing.select(3..3);
        for direction in [Direction::Backward, Direction::Forward] {
            assert_eq!(
                editing.deletion(Deletion::Word(direction)),
                Some((2..5, Edit::DeleteRange))
            );
        }
    }

    #[test]
    fn deletion_to_a_text_edge_stops_at_a_selection() {
        use Deletion::TextEdge;
        use Direction::{Backward, Forward};

        let mut editing = typed("abcd");
        for (selection, direction, expected) in [
            (2..2, Backward, Some(0..2)),
            (2..2, Forward, Some(2..4)),
            (0..0, Backward, None),
            (4..4, Forward, None),
            (1..3, Backward, Some(1..3)),
            (1..3, Forward, Some(1..3)),
        ] {
            editing.select(selection);
            assert_eq!(
                editing.deletion(TextEdge(direction)),
                expected.map(|range| (range, Edit::DeleteRange))
            );
        }
    }

    #[test]
    fn words_include_letters_with_marks_and_stop_at_punctuation() {
        let editing = typed("xin chào, thế giới");
        let text = editing.text();
        let comma = text.find(',').unwrap();
        assert_eq!(editing.next_word(0), 3);
        assert_eq!(editing.next_word(3), comma);
        assert_eq!(editing.next_word(comma), comma + 1);
        assert_eq!(
            editing.previous_word(text.len()),
            text.rfind("giới").unwrap()
        );
        assert_eq!(editing.previous_word(comma + 1), comma);
        assert_eq!(editing.previous_word(comma), 4);
        assert_eq!(editing.previous_word(4), 0);
        assert_eq!(editing.word_at(5), 4..comma);
        assert_eq!(editing.word_at(3), 0..3);
        assert_eq!(editing.word_at(comma), 4..comma);
        assert_eq!(
            editing.word_at(text.len()),
            text.rfind("giới").unwrap()..text.len()
        );
        let vi = typed("tiếng việt,");
        let vi_start = vi.text().find("việt").unwrap();
        let vi_end = vi_start + "việt".len();
        assert_eq!(vi.word_at(vi_end), vi_start..vi_end);
        assert_eq!(Editing::new().word_at(0), 0..0);
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let editing = typed("aệ😀b");
        let text = editing.text();
        for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let utf16 = editing.offset_to_utf16(offset);
            assert_eq!(editing.offset_from_utf16(utf16), offset);
        }
        // "😀" is two UTF-16 units.
        assert_eq!(editing.offset_to_utf16(text.len()), 5);
    }

    #[test]
    fn selection_extends_and_flips_around_its_anchor() {
        let mut editing = typed("abcdef");
        editing.move_to(3);
        editing.select_to(5);
        assert_eq!((editing.selection(), editing.cursor()), (3..5, 5));
        editing.select_to(1);
        assert_eq!((editing.selection(), editing.cursor()), (1..3, 1));
        assert!(editing.reversed());
        editing.select_to(4);
        assert_eq!((editing.selection(), editing.cursor()), (3..4, 4));
    }

    #[test]
    fn undo_and_redo_restore_ranges_without_a_drag() {
        let mut editing = typed("abc");
        editing.selection.begin(1, 2, || 0..3, || unreachable!());
        editing.replace(None, "xy", Edit::Other);
        editing.selection.begin(1, 3, || unreachable!(), || 0..2);
        assert!(editing.undo());
        assert_eq!(editing.selection(), 0..3);
        assert_eq!(editing.selection.mode, SelectMode::Character);
        assert!(editing.redo());
        assert_eq!(editing.selection(), 0..2);
        assert_eq!(editing.selection.mode, SelectMode::Character);
    }

    #[test]
    fn replacement_cannot_join_or_start_a_deletion_group() {
        let mut editing = typed("abcd");
        let backward = Edit::Deleting(Direction::Backward);
        editing.replace(Some(3..4), "", backward);
        editing.replace(Some(2..3), "x", backward);
        editing.replace(Some(2..3), "", backward);
        for expected in ["abx", "abc", "abcd"] {
            assert!(editing.undo());
            assert_eq!(editing.text(), expected);
        }
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut editing = typed("hello world");
        editing.select(0..5);
        editing.replace(None, "bye", Edit::Other);
        assert_eq!(editing.text(), "bye world");
        assert_eq!(editing.selection(), 3..3);
    }

    #[test]
    fn typing_without_a_pause_is_one_undo_entry() {
        let mut editing = typed("abc");
        assert!(editing.undo());
        assert_eq!(editing.text(), "");
        assert!(!editing.undo());
        assert!(editing.redo());
        assert_eq!(editing.text(), "abc");
        assert_eq!(editing.selection(), 3..3);
    }

    #[test]
    fn other_edits_and_moves_start_new_undo_entries() {
        let mut editing = typed("ab");
        editing.replace(None, "PASTED", Edit::Other);
        editing.replace(None, "c", Edit::Typing);
        editing.move_to(0);
        editing.replace(None, "d", Edit::Typing);
        assert_eq!(editing.text(), "dabPASTEDc");
        let mut states = vec![];
        while editing.undo() {
            states.push(editing.text().to_owned());
        }
        assert_eq!(states, ["abPASTEDc", "abPASTED", "ab", ""]);
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut editing = typed("abc");
        editing.undo();
        editing.replace(None, "x", Edit::Typing);
        assert!(!editing.redo());
        assert_eq!(editing.text(), "x");
    }

    #[test]
    fn an_edit_that_changes_nothing_is_not_recorded() {
        let mut editing = typed("abc");
        assert!(!editing.replace(None, "", Edit::Other));
        editing.undo();
        assert_eq!(editing.text(), "");
    }

    #[test]
    fn a_composition_is_one_undo_entry_made_when_it_is_committed() {
        let mut editing = typed("xin ");
        // Telex "vieetj" composes "việt" step by step.
        editing.compose(None, "v", None);
        editing.compose(None, "vi", None);
        editing.compose(None, "viê", None);
        assert_eq!(editing.marked(), Some(4..4 + "viê".len()));
        assert_eq!(editing.text(), "xin viê");
        // Undo does nothing while composing.
        assert!(!editing.undo());
        editing.replace(None, "việt", Edit::Typing);
        assert_eq!(editing.text(), "xin việt");
        assert_eq!(editing.marked(), None);
        assert_eq!(editing.cursor(), editing.text().len());

        assert!(editing.undo());
        assert_eq!(editing.text(), "xin ");
        assert!(editing.undo());
        assert_eq!(editing.text(), "");
    }

    #[test]
    fn a_composition_replaces_the_selection_and_can_place_the_cursor() {
        let mut editing = typed("hello world");
        editing.select(6..11);
        editing.compose(None, "ab", Some(1..1));
        assert_eq!(editing.text(), "hello ab");
        assert_eq!(editing.marked(), Some(6..8));
        assert_eq!(editing.selection(), 7..7);
    }

    #[test]
    fn a_canceled_composition_leaves_no_undo_entry() {
        let mut editing = typed("ab");
        editing.compose(None, "x", None);
        editing.compose(None, "", None);
        assert_eq!(editing.text(), "ab");
        assert_eq!(editing.marked(), None);
        editing.undo();
        assert_eq!(editing.text(), "");
    }

    #[test]
    fn unmark_keeps_the_composed_text() {
        let mut editing = Editing::new();
        editing.compose(None, "tiê", None);
        editing.unmark();
        assert_eq!((editing.text(), editing.marked()), ("tiê", None));
        assert!(editing.undo());
        assert_eq!(editing.text(), "");
    }

    #[test]
    fn a_bounded_history_drops_the_oldest_entries() {
        let limit = HistoryLimit {
            entries: 2,
            bytes: 1024,
        };
        let mut editing = Editing::with_history_limit(limit);
        for text in ["a", "b", "c"] {
            editing.replace(None, text, Edit::Other);
        }
        assert_eq!(editing.undo_len(), 2);
        assert!(editing.undo() && editing.undo());
        assert!(!editing.undo());
        assert_eq!(editing.text(), "a");

        let mut editing = Editing::with_history_limit(HistoryLimit {
            entries: 100,
            bytes: 10,
        });
        editing.set_text("x".repeat(6));
        editing.replace(None, "y", Edit::Other);
        editing.replace(None, "z", Edit::Other);
        // Each entry keeps 6 or 7 bytes; only the newest fits in 10.
        assert_eq!(editing.undo_len(), 1);
        assert!(editing.undo());
        assert_eq!(editing.text(), format!("{}y", "x".repeat(6)));
    }

    #[test]
    fn set_text_forgets_history() {
        let mut editing = typed("abc");
        editing.set_text("new".into());
        assert_eq!(editing.selection(), 3..3);
        assert!(!editing.undo());
        assert_eq!(editing.text(), "new");
    }
}
