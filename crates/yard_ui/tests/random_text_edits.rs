#[path = "support/random.rs"]
mod random;

use gpui::{
    AppContext, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use random::{Rng, format_ops, minimize_prefix, parse_env_u64, selected_seeds};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, v_flex};

const FIXED_SEEDS: &[u64] = &[
    0x1357_9bdf_2468_ace0,
    0x2468_ace0_1357_9bdf,
    0x9e37_79b9_7f4a_7c15,
    0xfeed_face_cafe_beef,
    0x0000_0000_0000_0042,
    0x7123_4567_89ab_cdef,
];
const DEFAULT_OPS_PER_SEED: usize = 70;
const TEXT_AREA_HISTORY_LIMIT: usize = 100;

#[cfg(target_os = "macos")]
mod keys {
    pub const WORD_LEFT: &str = "alt-left";
    pub const WORD_RIGHT: &str = "alt-right";
    pub const LINE_START: &str = "cmd-left";
    pub const LINE_END: &str = "cmd-right";
    pub const SELECT_WORD_LEFT: &str = "alt-shift-left";
    pub const SELECT_WORD_RIGHT: &str = "alt-shift-right";
    pub const SELECT_LINE_START: &str = "cmd-shift-left";
    pub const SELECT_LINE_END: &str = "cmd-shift-right";
    pub const WORD_BACKSPACE: &str = "alt-backspace";
    pub const WORD_DELETE: &str = "alt-delete";
    pub const DELETE_TO_LINE_START: &str = "cmd-backspace";
    pub const DELETE_TO_LINE_END: &str = "cmd-delete";
    pub const SELECT_ALL: &str = "cmd-a";
    pub const PASTE: &str = "cmd-v";
    pub const CUT: &str = "cmd-x";
    pub const UNDO: &str = "cmd-z";
    pub const REDO: &str = "cmd-shift-z";
}

#[cfg(not(target_os = "macos"))]
mod keys {
    pub const WORD_LEFT: &str = "ctrl-left";
    pub const WORD_RIGHT: &str = "ctrl-right";
    pub const LINE_START: &str = "home";
    pub const LINE_END: &str = "end";
    pub const SELECT_WORD_LEFT: &str = "ctrl-shift-left";
    pub const SELECT_WORD_RIGHT: &str = "ctrl-shift-right";
    pub const SELECT_LINE_START: &str = "shift-home";
    pub const SELECT_LINE_END: &str = "shift-end";
    pub const WORD_BACKSPACE: &str = "ctrl-backspace";
    pub const WORD_DELETE: &str = "ctrl-delete";
    pub const SELECT_ALL: &str = "ctrl-a";
    pub const PASTE: &str = "ctrl-v";
    pub const CUT: &str = "ctrl-x";
    pub const UNDO: &str = "ctrl-z";
    pub const REDO: &str = "ctrl-shift-z";
}

const TYPE_TOKENS: &[&str] = &[
    "a",
    "b",
    "1",
    "_",
    " ",
    ".",
    ",",
    "é",
    "e\u{0301}",
    "ệ",
    "đ",
    "日",
    "本",
    "ع",
    "ก",
    "\u{200b}",
    "👩\u{200d}💻",
    "👨\u{200d}👩\u{200d}👧\u{200d}👦",
    "🇻🇳",
    "👍🏽",
    "\t",
    "\u{feff}",
    "\u{0007}",
];

const PASTE_TOKENS: &[&str] = &[
    "hello world",
    "one\ntwo",
    "a\r\nb\rc",
    "x\u{85}y\u{2028}z\u{2029}w",
    "t1\tt2",
    "   ",
    "café e\u{0301} 🇻🇳",
    "日本語 👩\u{200d}💻 ع",
    "ก\u{200b}ข\u{200b}ค",
    "\u{0000}\u{0007}\u{feff}",
    "",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Input,
    Area,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharClass {
    Space,
    Punctuation,
    Word,
}

fn char_class(grapheme: &str) -> CharClass {
    match grapheme.chars().next() {
        Some(c) if c.is_whitespace() => CharClass::Space,
        Some(c) if c.is_alphanumeric() || c == '_' => CharClass::Word,
        _ => CharClass::Punctuation,
    }
}

fn normalize(raw: &str, kind: Kind) -> Option<String> {
    let (nl, tab) = match kind {
        Kind::Input => (' ', " "),
        Kind::Area => ('\n', "    "),
    };
    let mut out = String::with_capacity(raw.len());
    let mut removed = 0usize;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push(nl);
            }
            '\n' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push(nl),
            '\t' => out.push_str(tab),
            c if c.is_control() || c == '\u{feff}' => removed += 1,
            c => out.push(c),
        }
    }
    (removed == 0 || !out.is_empty()).then_some(out)
}

fn grapheme_points(text: &str) -> Vec<usize> {
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect()
}

fn prev_grapheme(text: &str, offset: usize) -> usize {
    let pts = grapheme_points(text);
    let i = pts.partition_point(|&p| p < offset);
    pts[i.saturating_sub(1)]
}

fn next_grapheme(text: &str, offset: usize) -> usize {
    let pts = grapheme_points(text);
    let i = pts.partition_point(|&p| p <= offset);
    pts.get(i).copied().unwrap_or(text.len())
}

fn prev_word(text: &str, offset: usize) -> usize {
    let mut it = text[..offset].grapheme_indices(true).rev().peekable();
    let mut start = offset;
    while let Some((i, _)) = it.next_if(|(_, g)| char_class(g) == CharClass::Space) {
        start = i;
    }
    if let Some((i, first)) = it.next() {
        start = i;
        let k = char_class(first);
        while let Some((i, _)) = it.next_if(|(_, g)| char_class(g) == k) {
            start = i;
        }
    }
    start
}

fn next_word(text: &str, offset: usize) -> usize {
    let mut it = text[offset..].grapheme_indices(true).peekable();
    let mut end = offset;
    while let Some((i, g)) = it.next_if(|(_, g)| char_class(g) == CharClass::Space) {
        end = offset + i + g.len();
    }
    if let Some((i, first)) = it.next() {
        end = offset + i + first.len();
        let k = char_class(first);
        while let Some((i, g)) = it.next_if(|(_, g)| char_class(g) == k) {
            end = offset + i + g.len();
        }
    }
    end
}

fn word_delete_len<'a>(graphemes: impl Iterator<Item = &'a str>, backward: bool) -> usize {
    let mut it = graphemes.peekable();
    let nl = it.next_if(|g| g.ends_with('\n'));
    let mut bytes = nl.map_or(0, str::len);
    if nl.is_some() && backward {
        return bytes;
    }
    let mut line = it.take_while(|g| !g.ends_with('\n')).peekable();
    let mut spaces = 0usize;
    while let Some(sp) = line.next_if(|g| char_class(g) == CharClass::Space) {
        bytes += sp.len();
        spaces += 1;
    }
    if nl.is_none()
        && spaces < 2
        && let Some(first) = line.next()
    {
        let k = char_class(first);
        bytes += first.len();
        bytes += line
            .take_while(|g| char_class(g) == k)
            .map(str::len)
            .sum::<usize>();
    }
    bytes
}

fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut seen = 0usize;
    for (i, c) in text.char_indices() {
        if seen >= utf16 {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snap {
    text: String,
    anchor: usize,
    cursor: usize,
}

impl Snap {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn reversed(&self) -> bool {
        self.cursor < self.anchor
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupKind {
    Typing,
    BackDelete,
    FwdDelete,
}

struct Model {
    kind: Kind,
    text: String,
    anchor: usize,
    cursor: usize,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last_group: Option<(GroupKind, usize)>,
}

impl Model {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            text: String::new(),
            anchor: 0,
            cursor: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            last_group: None,
        }
    }

    fn snap(&self) -> Snap {
        Snap {
            text: self.text.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }

    fn range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn restore(&mut self, snap: Snap) {
        self.text = snap.text;
        self.anchor = snap.anchor;
        self.cursor = snap.cursor;
    }

    fn push_undo(&mut self, before: Snap) {
        self.undo.push(before);
        self.redo.clear();
        if self.kind == Kind::Area && self.undo.len() > TEXT_AREA_HISTORY_LIMIT {
            let excess = self.undo.len() - TEXT_AREA_HISTORY_LIMIT;
            self.undo.drain(..excess);
        }
    }

    fn replace_range(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        group: Option<GroupKind>,
        starts_new: bool,
        ends_after: bool,
    ) {
        let changed = self.text[range.clone()] != *new_text;
        if range.is_empty() && new_text.is_empty() {
            return;
        }
        let joins = !starts_new
            && group.is_some()
            && self.last_group.is_some_and(|(prev, prev_cursor)| {
                if Some(prev) != group {
                    return false;
                }
                match prev {
                    GroupKind::Typing => range.is_empty() && range.start == prev_cursor,
                    GroupKind::BackDelete => new_text.is_empty() && range.end == prev_cursor,
                    GroupKind::FwdDelete => new_text.is_empty() && range.start == prev_cursor,
                }
            });
        let before = (!joins && changed).then(|| self.snap());
        self.text.replace_range(range.clone(), new_text);
        let cursor = range.start + new_text.len();
        self.anchor = cursor;
        self.cursor = cursor;
        if let Some(before) = before {
            self.push_undo(before);
        } else if changed {
            self.redo.clear();
        }
        self.last_group = if ends_after {
            None
        } else {
            group.map(|g| (g, cursor))
        };
    }

    fn type_text(&mut self, raw: &str) {
        let Some(text) = normalize(raw, self.kind) else {
            return;
        };
        if text.is_empty() && self.range().is_empty() {
            return;
        }
        let typed = match self.kind {
            Kind::Input => raw,
            Kind::Area => &text,
        };
        let mut gs = typed.graphemes(true);
        let single = gs.next().filter(|g| *g != "\n" && gs.next().is_none());
        let range = self.range();
        let Some(single) = single else {
            self.replace_range(range, &text, None, true, true);
            return;
        };
        let is_space = single.chars().all(char::is_whitespace);
        let starts_new = self.kind == Kind::Area && is_space;
        let ends_after = text.chars().any(char::is_whitespace) && self.kind == Kind::Input;
        self.replace_range(
            range,
            &text,
            Some(GroupKind::Typing),
            starts_new,
            ends_after,
        );
    }

    fn paste(&mut self, raw: &str) {
        let Some(text) = normalize(raw, self.kind) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let range = self.range();
        self.replace_range(range, &text, None, true, true);
    }

    fn newline(&mut self) {
        if self.kind == Kind::Area {
            let range = self.range();
            self.replace_range(range, "\n", None, true, true);
        }
    }

    fn move_to(&mut self, offset: usize) {
        self.anchor = offset;
        self.cursor = offset;
        self.last_group = None;
    }

    fn select_to(&mut self, offset: usize) {
        self.cursor = offset;
        self.last_group = None;
    }

    fn line_start(&self, offset: usize) -> usize {
        if self.kind == Kind::Input {
            0
        } else {
            self.text[..offset].rfind('\n').map_or(0, |i| i + 1)
        }
    }

    fn line_end(&self, offset: usize) -> usize {
        if self.kind == Kind::Input {
            self.text.len()
        } else {
            self.text[offset..]
                .find('\n')
                .map_or(self.text.len(), |i| offset + i)
        }
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snap());
            self.restore(prev);
            self.last_group = None;
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.snap());
            self.restore(next);
            self.last_group = None;
        }
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::Type(s) => self.type_text(s),
            Op::Paste(s) => self.paste(s),
            Op::Newline => self.newline(),
            Op::Left => {
                let r = self.range();
                let next = if r.is_empty() {
                    prev_grapheme(&self.text, r.start)
                } else {
                    r.start
                };
                self.move_to(next);
            }
            Op::Right => {
                let r = self.range();
                let next = if r.is_empty() {
                    next_grapheme(&self.text, r.end)
                } else {
                    r.end
                };
                self.move_to(next);
            }
            Op::SelectLeft => self.select_to(prev_grapheme(&self.text, self.cursor)),
            Op::SelectRight => self.select_to(next_grapheme(&self.text, self.cursor)),
            Op::WordLeft => {
                let offset = prev_word(&self.text, self.cursor);
                self.move_to(offset);
            }
            Op::WordRight => {
                let offset = next_word(&self.text, self.cursor);
                self.move_to(offset);
            }
            Op::SelectWordLeft => self.select_to(prev_word(&self.text, self.cursor)),
            Op::SelectWordRight => self.select_to(next_word(&self.text, self.cursor)),
            Op::LineStart => {
                let offset = self.line_start(self.cursor);
                self.move_to(offset);
            }
            Op::LineEnd => {
                let offset = self.line_end(self.cursor);
                self.move_to(offset);
            }
            Op::SelectLineStart => {
                let offset = self.line_start(self.cursor);
                self.select_to(offset);
            }
            Op::SelectLineEnd => {
                let offset = self.line_end(self.cursor);
                self.select_to(offset);
            }
            Op::SelectAll => {
                self.anchor = 0;
                self.cursor = self.text.len();
                self.last_group = None;
            }
            Op::Backspace => {
                let r = self.range();
                if !r.is_empty() {
                    self.replace_range(r, "", None, true, true);
                } else {
                    let start = prev_grapheme(&self.text, r.start);
                    self.replace_range(
                        start..r.start,
                        "",
                        Some(GroupKind::BackDelete),
                        false,
                        false,
                    );
                }
            }
            Op::Delete => {
                let r = self.range();
                if !r.is_empty() {
                    self.replace_range(r, "", None, true, true);
                } else {
                    let end = next_grapheme(&self.text, r.start);
                    self.replace_range(r.start..end, "", Some(GroupKind::FwdDelete), false, false);
                }
            }
            Op::WordBackspace => {
                let r = self.range();
                let del = if !r.is_empty() {
                    r
                } else {
                    let len = word_delete_len(self.text[..r.end].graphemes(true).rev(), true);
                    r.end - len..r.end
                };
                self.replace_range(del, "", None, true, true);
            }
            Op::WordDelete => {
                let r = self.range();
                let del = if !r.is_empty() {
                    r
                } else {
                    let len = word_delete_len(self.text[r.start..].graphemes(true), false);
                    r.start..r.start + len
                };
                self.replace_range(del, "", None, true, true);
            }
            #[cfg(target_os = "macos")]
            Op::DeleteToLineStart => {
                let r = self.range();
                let del = if !r.is_empty() {
                    r
                } else if self.kind == Kind::Input {
                    0..r.end
                } else {
                    match self.text[..r.end].rfind('\n') {
                        Some(i) if i + 1 == r.end => prev_grapheme(&self.text, r.end)..r.end,
                        Some(i) => i + 1..r.end,
                        None => 0..r.end,
                    }
                };
                self.replace_range(del, "", None, true, true);
            }
            #[cfg(target_os = "macos")]
            Op::DeleteToLineEnd => {
                let r = self.range();
                let del = if !r.is_empty() {
                    r
                } else if self.kind == Kind::Input {
                    r.start..self.text.len()
                } else {
                    match self.text[r.start..].find('\n') {
                        Some(0) => r.start..next_grapheme(&self.text, r.start),
                        Some(i) => r.start..r.start + i,
                        None => r.start..self.text.len(),
                    }
                };
                self.replace_range(del, "", None, true, true);
            }
            Op::Cut => {
                let r = self.range();
                if !r.is_empty() {
                    self.replace_range(r, "", None, true, true);
                }
            }
            Op::Undo => self.undo(),
            Op::Redo => self.redo(),
        }
    }
}

#[derive(Clone, Debug)]
enum Op {
    Type(&'static str),
    Paste(&'static str),
    Newline,
    Left,
    Right,
    SelectLeft,
    SelectRight,
    WordLeft,
    WordRight,
    SelectWordLeft,
    SelectWordRight,
    LineStart,
    LineEnd,
    SelectLineStart,
    SelectLineEnd,
    SelectAll,
    Backspace,
    Delete,
    WordBackspace,
    WordDelete,
    #[cfg(target_os = "macos")]
    DeleteToLineStart,
    #[cfg(target_os = "macos")]
    DeleteToLineEnd,
    Cut,
    Undo,
    Redo,
}

fn random_op(rng: &mut Rng, kind: Kind) -> Op {
    match rng.pick(36) {
        0..=11 => Op::Type(TYPE_TOKENS[rng.pick(TYPE_TOKENS.len())]),
        12..=14 => Op::Paste(PASTE_TOKENS[rng.pick(PASTE_TOKENS.len())]),
        15 if kind == Kind::Area => Op::Newline,
        15 => Op::Type(" "),
        16 => Op::Left,
        17 => Op::Right,
        18 => Op::SelectLeft,
        19 => Op::SelectRight,
        20 => Op::WordLeft,
        21 => Op::WordRight,
        22 => Op::SelectWordLeft,
        23 => Op::SelectWordRight,
        24 => Op::LineStart,
        25 => Op::LineEnd,
        26 => Op::SelectLineStart,
        27 => Op::SelectLineEnd,
        28 => Op::SelectAll,
        29 => Op::Backspace,
        30 => Op::Delete,
        31 => Op::WordBackspace,
        32 => Op::WordDelete,
        #[cfg(target_os = "macos")]
        33 => Op::DeleteToLineStart,
        #[cfg(target_os = "macos")]
        34 => Op::DeleteToLineEnd,
        #[cfg(not(target_os = "macos"))]
        33 => Op::Backspace,
        #[cfg(not(target_os = "macos"))]
        34 => Op::Delete,
        35 => Op::Cut,
        _ => unreachable!(),
    }
}

fn random_ops(rng: &mut Rng, kind: Kind, len: usize) -> Vec<Op> {
    let mut ops = Vec::with_capacity(len);
    for _ in 0..len {
        let roll = rng.pick(10);
        if roll == 0 {
            ops.push(Op::Undo);
        } else if roll == 1 {
            ops.push(Op::Redo);
        } else {
            ops.push(random_op(rng, kind));
        }
    }
    ops
}

struct InputHost {
    input: Entity<TextInput>,
    root: FocusHandle,
}
impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .track_focus(&self.root)
            .child(div().w(px(2400.)).child(self.input.clone()))
    }
}

struct AreaHost {
    area: Entity<TextArea>,
    root: FocusHandle,
}
impl Render for AreaHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .track_focus(&self.root)
            .child(div().w(px(2400.)).child(self.area.clone()))
    }
}

enum Field {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

struct Harness {
    field: Field,
    cx: VisualTestContext,
}

impl Harness {
    fn open(app: &mut TestAppContext, kind: Kind) -> Self {
        app.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let (window, field) = match kind {
            Kind::Input => {
                let window = app.open_window(size(px(2440.), px(400.)), |window, cx| {
                    let input = cx.new(|cx| TextInput::new(window, cx));
                    InputHost {
                        input,
                        root: cx.focus_handle(),
                    }
                });
                let input = window
                    .root(app)
                    .unwrap()
                    .read_with(app, |h, _| h.input.clone());
                (window.into(), Field::Input(input))
            }
            Kind::Area => {
                let window = app.open_window(size(px(2440.), px(400.)), |window, cx| {
                    let area = cx.new(|cx| TextArea::new(window, cx).rows(12));
                    AreaHost {
                        area,
                        root: cx.focus_handle(),
                    }
                });
                let area = window
                    .root(app)
                    .unwrap()
                    .read_with(app, |h, _| h.area.clone());
                (window.into(), Field::Area(area))
            }
        };
        let mut cx = VisualTestContext::from_window(window, app);
        cx.update(|window, cx| {
            window.activate_window();
            match &field {
                Field::Input(e) => e.focus_handle(cx).focus(window, cx),
                Field::Area(e) => e.focus_handle(cx).focus(window, cx),
            }
        });
        let mut h = Self { field, cx };
        h.draw();
        h
    }

    fn draw(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn key(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        self.draw();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => {
                e.update(cx, |input, cx| {
                    input.replace_text_in_range(None, text, window, cx);
                });
            }
            Field::Area(e) => {
                e.update(cx, |area, cx| {
                    area.replace_text_in_range(None, text, window, cx);
                });
            }
        });
        self.draw();
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::Type(s) => self.type_text(s),
            Op::Paste(s) => {
                self.cx
                    .write_to_clipboard(ClipboardItem::new_string((*s).to_owned()));
                self.key(keys::PASTE);
            }
            Op::Newline => self.key("enter"),
            Op::Left => self.key("left"),
            Op::Right => self.key("right"),
            Op::SelectLeft => self.key("shift-left"),
            Op::SelectRight => self.key("shift-right"),
            Op::WordLeft => self.key(keys::WORD_LEFT),
            Op::WordRight => self.key(keys::WORD_RIGHT),
            Op::SelectWordLeft => self.key(keys::SELECT_WORD_LEFT),
            Op::SelectWordRight => self.key(keys::SELECT_WORD_RIGHT),
            Op::LineStart => self.key(keys::LINE_START),
            Op::LineEnd => self.key(keys::LINE_END),
            Op::SelectLineStart => self.key(keys::SELECT_LINE_START),
            Op::SelectLineEnd => self.key(keys::SELECT_LINE_END),
            Op::SelectAll => self.key(keys::SELECT_ALL),
            Op::Backspace => self.key("backspace"),
            Op::Delete => self.key("delete"),
            Op::WordBackspace => self.key(keys::WORD_BACKSPACE),
            Op::WordDelete => self.key(keys::WORD_DELETE),
            #[cfg(target_os = "macos")]
            Op::DeleteToLineStart => self.key(keys::DELETE_TO_LINE_START),
            #[cfg(target_os = "macos")]
            Op::DeleteToLineEnd => self.key(keys::DELETE_TO_LINE_END),
            Op::Cut => self.key(keys::CUT),
            Op::Undo => self.key(keys::UNDO),
            Op::Redo => self.key(keys::REDO),
        }
    }

    fn state(&mut self) -> Snap {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |input, cx| {
                let text = input.text().to_owned();
                let sel = input
                    .selected_text_range(false, window, cx)
                    .expect("input reports selection");
                let start = utf16_to_byte(&text, sel.range.start);
                let end = utf16_to_byte(&text, sel.range.end);
                let (anchor, cursor) = if sel.reversed {
                    (end, start)
                } else {
                    (start, end)
                };
                Snap {
                    text,
                    anchor,
                    cursor,
                }
            }),
            Field::Area(e) => e.read_with(cx, |area, _| {
                let sel = area.selection();
                let reversed = area.selection_reversed();
                let (anchor, cursor) = if reversed {
                    (sel.end, sel.start)
                } else {
                    (sel.start, sel.end)
                };
                let caret = area.caret().0;
                assert_eq!(
                    caret, cursor,
                    "TextArea caret {caret} disagrees with selection endpoint {cursor}"
                );
                Snap {
                    text: area.text().to_owned(),
                    anchor,
                    cursor,
                }
            }),
        })
    }

    fn undo_len(&self) -> Option<usize> {
        match &self.field {
            Field::Input(_) => None,
            Field::Area(e) => Some(e.read_with(&self.cx, |area, _| area.undo_len())),
        }
    }
}

fn check_state(label: &str, actual: &Snap, expected: &Snap) -> Result<(), String> {
    if actual.text != expected.text
        || actual.range() != expected.range()
        || actual.reversed() != expected.reversed()
    {
        return Err(format!(
            "{label}\n  actual:   text={:?} sel={:?} reversed={} caret={}\n  expected: text={:?} sel={:?} reversed={} caret={}",
            actual.text,
            actual.range(),
            actual.reversed(),
            actual.cursor,
            expected.text,
            expected.range(),
            expected.reversed(),
            expected.cursor,
        ));
    }
    Ok(())
}

fn run_ops(base_cx: &mut TestAppContext, kind: Kind, ops: &[Op]) -> Result<(), String> {
    let mut app = base_cx.new_app();
    let mut h = Harness::open(&mut app, kind);
    let mut model = Model::new(kind);

    for (i, op) in ops.iter().enumerate() {
        model.apply(op);
        h.apply(op);
        let actual = h.state();
        let expected = model.snap();
        check_state(&format!("step {i} {op:?}"), &actual, &expected)?;
        if let Some(undo_len) = h.undo_len() {
            if undo_len > TEXT_AREA_HISTORY_LIMIT {
                return Err(format!(
                    "step {i} {op:?}: undo_len={undo_len} exceeds limit {TEXT_AREA_HISTORY_LIMIT}"
                ));
            }
            if undo_len != model.undo.len() {
                return Err(format!(
                    "step {i} {op:?}: undo_len={undo_len} != expected {}",
                    model.undo.len()
                ));
            }
        }
    }

    // Undo all the way to the oldest retained state, plus one extra no-op undo.
    let undo_steps = model.undo.len();
    for step in 0..=undo_steps {
        model.undo();
        h.key(keys::UNDO);
        check_state(
            &format!("undo-to-start step {step}/{undo_steps}"),
            &h.state(),
            &model.snap(),
        )?;
    }

    // Redo all the way back to the end, plus one extra no-op redo.
    let redo_steps = model.redo.len();
    for step in 0..=redo_steps {
        model.redo();
        h.key(keys::REDO);
        check_state(
            &format!("redo-to-end step {step}/{redo_steps}"),
            &h.state(),
            &model.snap(),
        )?;
    }

    Ok(())
}

fn run_suite(cx: &mut TestAppContext, kind: Kind) {
    for seed in selected_seeds(FIXED_SEEDS) {
        let mut rng = Rng(seed);
        let ops = random_ops(&mut rng, kind, DEFAULT_OPS_PER_SEED);
        if run_ops(cx, kind, &ops).is_err() {
            let (len, err) = minimize_prefix(&ops, |prefix| run_ops(cx, kind, prefix));
            panic!(
                "random_text_edits ({kind:?}) failed\nseed=0x{seed:016x} ({seed}) prefix_len={len}\n{err}\noperations:\n{}",
                format_ops(&ops[..len])
            );
        }
    }
}

#[gpui::test]
fn random_text_input_edits_match_model(cx: &mut TestAppContext) {
    run_suite(cx, Kind::Input);
}

#[gpui::test]
fn random_text_area_edits_match_model(cx: &mut TestAppContext) {
    run_suite(cx, Kind::Area);
}

#[gpui::test]
fn random_text_area_respects_history_group_limit(cx: &mut TestAppContext) {
    let seed = parse_env_u64("YARD_TEST_SEED").unwrap_or(FIXED_SEEDS[0]);
    let mut rng = Rng(seed);
    let mut ops = Vec::with_capacity(130);
    for i in 0..130 {
        ops.push(Op::Paste(PASTE_TOKENS[rng.pick(PASTE_TOKENS.len() - 1)]));
        if i % 5 == 0 {
            ops.push(Op::Newline);
        }
    }
    if let Err(err) = run_ops(cx, Kind::Area, &ops) {
        let (len, min_err) = minimize_prefix(&ops, |prefix| run_ops(cx, Kind::Area, prefix));
        panic!(
            "random_text_edits (Area history limit) failed\nseed=0x{seed:016x} ({seed}) prefix_len={len}\n{min_err} (full: {err})\noperations:\n{}",
            format_ops(&ops[..len])
        );
    }
}
