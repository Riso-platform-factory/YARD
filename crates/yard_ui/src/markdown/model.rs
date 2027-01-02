//! CommonMark event model for complete document parses.
pub(super) mod background;
use crate::text_area::{layout::Layout, runs::A11yRuns};
use crate::{RichText, Span, TextColor};
use gpui::{Bounds, FocusHandle, Pixels, Point, SharedString, TextAlign};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
};

#[derive(Clone)]
pub(super) enum Kind {
    Paragraph,
    Heading(usize),
    List(Option<u64>),
    Item,
    Quote,
    Code(String),
    Table(Vec<Alignment>),
    Row,
    Cell,
    Rule,
}

pub(super) struct Block {
    pub key: u64,
    pub source: usize,
    pub range: Range<usize>,
    pub kind: Kind,
    pub children: Vec<Block>,
    pub leaf: Option<Rc<Leaf>>,
    pub task: Option<bool>,
    pub quoted: bool,
}

pub(super) struct Leaf {
    pub source: usize,
    pub key: u64,
    pub start: usize,
    pub content: RichText,
    pub value: SharedString,
    pub heading: usize,
    pub code: bool,
    pub muted: bool,
    pub cache: RefCell<Vec<Rc<Layout>>>,
    pub final_width: Cell<Option<Pixels>>,
    pub style: RefCell<Option<RunStyle>>,
    pub frame: RefCell<Option<(Bounds<Pixels>, Rc<Layout>)>>,
    pub clip: Cell<Option<Bounds<Pixels>>>,
    pub runs: RefCell<A11yRuns>,
    pub focus: RefCell<Vec<FocusHandle>>,
    pub align: Cell<TextAlign>,
    pub source_map: Vec<(Range<usize>, Range<usize>)>,
    pub links: Vec<crate::rich_text::RichTextLink>,
}

#[derive(PartialEq)]
pub(super) struct RunStyle {
    pub code_font: gpui::Font,
    pub accent: gpui::Hsla,
    pub code_background: gpui::Hsla,
    pub muted: gpui::Hsla,
    pub appearance: theme::Appearance,
}

#[derive(Clone, Default)]
struct Inline {
    in_link: usize,
    bold: usize,
    italic: usize,
    strike: usize,
    url: Option<String>,
    urls: Vec<(Option<String>, bool, bool)>,
    suppress_links: bool,
    verbatim_link: bool,
    group: usize,
}

impl Inline {
    fn span(&self, text: &str, code: bool) -> Span {
        let mut span = Span::new(SharedString::new(text));
        if self.bold > 0 {
            span = span.bold();
        }
        if self.italic > 0 {
            span = span.italic();
        }
        if self.strike > 0 {
            span = span.strikethrough();
        }
        if code {
            span = span.code();
        }
        if let Some(url) = &self.url {
            span = span.link(url.clone());
        }
        span
    }

    fn push(
        &mut self,
        target: &mut RichText,
        text: &str,
        code: bool,
        groups: &mut Vec<(usize, usize)>,
    ) {
        if code || self.url.is_some() || !self.urls.is_empty() {
            *target = if code {
                std::mem::take(target).span_verbatim(self.span(text, code))
            } else {
                std::mem::take(target).span(self.span(text, code))
            };
            groups.push((target.plain_text().len(), self.group));
            return;
        }
        let mut finder = linkify::LinkFinder::new();
        finder.kinds(&[linkify::LinkKind::Url, linkify::LinkKind::Email]);
        let mut end = 0;
        for link in finder.links(text) {
            let start = if *link.kind() == linkify::LinkKind::Email
                && text[..link.start()]
                    .get(link.start().saturating_sub(7)..)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mailto:"))
            {
                link.start() - "mailto:".len()
            } else {
                link.start()
            };
            if start < end {
                continue;
            }
            let url = &text[start..link.end()];
            if !["https://", "http://", "mailto:"].iter().any(|prefix| {
                url.get(..prefix.len())
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case(prefix))
            }) {
                continue;
            }
            *target = std::mem::take(target).span(self.span(&text[end..start], false));
            groups.push((target.plain_text().len(), self.group));
            self.group += 1;
            let mut style = self.clone();
            style.url = Some(url.to_owned());
            *target = std::mem::take(target).span(style.span(url, false));
            groups.push((target.plain_text().len(), self.group));
            self.group += 1;
            end = link.end();
        }
        *target = std::mem::take(target).span(self.span(&text[end..], false));
        groups.push((target.plain_text().len(), self.group));
    }
}

enum Continuation {
    Quote,
    Indent(usize),
}

struct Pending {
    block: Block,
    text: RichText,
    mapping: Vec<(Range<usize>, Range<usize>)>,
    groups: Vec<(usize, usize)>,
    flatten: bool,
    html: bool,
    text_source: Option<usize>,
    trailing_cr: bool,
}

pub(super) fn parse(source: &str, generation: u64) -> Vec<Block> {
    let base = 0;
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut stack: Vec<Pending> = Vec::new();
    let mut containers = 0;
    let mut prefixes = Vec::new();
    let mut quotes = 0;
    let mut roots = Vec::new();
    let mut inline = Inline::default();
    let parser = Parser::new_ext(source, options);
    let mut events = parser.into_offset_iter().peekable();
    while let Some((mut event, mut range)) = events.next() {
        let mut pieces = Vec::new();
        // Entities and escapes can split a visible URL across adjacent text
        // events. Find links after joining those pieces, as rich spans see them.
        if matches!(event, Event::Text(_)) && matches!(events.peek(), Some((Event::Text(_), _))) {
            let Event::Text(text) = event else {
                unreachable!()
            };
            pieces.push((text.clone(), range.clone()));
            let mut text = text.to_string();
            while let Some((Event::Text(next), next_range)) =
                events.next_if(|(event, _)| matches!(event, Event::Text(_)))
            {
                text.push_str(&next);
                range.end = next_range.end;
                pieces.push((next, next_range));
            }
            event = Event::Text(text.into());
        }
        let kind = match &event {
            Event::Start(Tag::Paragraph | Tag::HtmlBlock) => Some(Kind::Paragraph),
            Event::Start(Tag::Heading { level, .. }) => Some(Kind::Heading(*level as usize)),
            Event::Start(Tag::List(start)) => Some(Kind::List(*start)),
            Event::Start(Tag::Item) => Some(Kind::Item),
            Event::Start(Tag::BlockQuote(_)) => Some(Kind::Quote),
            Event::Start(Tag::CodeBlock(kind)) => Some(Kind::Code(match kind {
                CodeBlockKind::Fenced(lang) => lang
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                CodeBlockKind::Indented => String::new(),
            })),
            Event::Start(Tag::Table(align)) => Some(Kind::Table(align.clone())),
            Event::Start(Tag::TableHead) => Some(Kind::Row),
            Event::Start(Tag::TableRow) => Some(Kind::Row),
            Event::Start(Tag::TableCell) => Some(Kind::Cell),
            Event::Rule => Some(Kind::Rule),
            _ => None,
        };
        if let Some(kind) = kind {
            // Inline content in tight list items precedes their nested list.
            if let Some(parent) = stack.last_mut() {
                flush(parent);
            }
            let quoted = quotes > 0;
            let key = crate::a11y_producer::synthetic(
                gpui::accesskit::NodeId(generation),
                (
                    base + range.start,
                    std::mem::discriminant(&kind),
                    stack.len(),
                    stack.last().map_or(0, |parent| parent.block.children.len()),
                ),
            )
            .0;
            let block = Block {
                key,
                source: if matches!(kind, Kind::Cell)
                    && stack.last().is_some_and(|parent| {
                        matches!(parent.block.kind, Kind::Row) && parent.block.children.is_empty()
                    }) {
                    stack.last().unwrap().block.source
                } else {
                    base + range.start
                },
                range: 0..0,
                kind,
                children: Vec::new(),
                leaf: None,
                task: None,
                quoted,
            };
            if matches!(event, Event::Rule) {
                if let Some(parent) = stack.last_mut() {
                    parent.block.children.push(block);
                } else {
                    roots.push(block);
                }
            } else {
                let flatten = (containers >= 32
                    && matches!(block.kind, Kind::Quote | Kind::List(_)))
                    || stack.last().is_some_and(|p| p.flatten) && matches!(block.kind, Kind::Item);
                containers += usize::from(matches!(block.kind, Kind::Quote | Kind::List(_)));
                quotes += usize::from(matches!(block.kind, Kind::Quote));
                match block.kind {
                    Kind::Quote => prefixes.push(Continuation::Quote),
                    Kind::Item => {
                        prefixes.push(Continuation::Indent(item_indent(&source[range.clone()])))
                    }
                    _ => {}
                }
                stack.push(Pending {
                    block,
                    text: RichText::new(),
                    mapping: Vec::new(),
                    groups: Vec::new(),
                    flatten,
                    html: matches!(event, Event::Start(Tag::HtmlBlock)),
                    text_source: None,
                    trailing_cr: false,
                });
            }
            continue;
        }
        if matches!(
            event,
            Event::Text(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Code(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::Start(
                    Tag::Strong
                        | Tag::Emphasis
                        | Tag::Strikethrough
                        | Tag::Link { .. }
                        | Tag::Image { .. }
                )
        ) && let Some(parent) = stack.last_mut()
        {
            parent.text_source.get_or_insert(base + range.start);
        }
        match event {
            Event::End(
                TagEnd::Paragraph
                | TagEnd::HtmlBlock
                | TagEnd::Heading(_)
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell,
            ) => {
                if let Some(mut pending) = stack.pop() {
                    if matches!(pending.block.kind, Kind::Quote | Kind::Item) {
                        prefixes.pop();
                    }
                    containers -=
                        usize::from(matches!(pending.block.kind, Kind::Quote | Kind::List(_)));
                    quotes -= usize::from(matches!(pending.block.kind, Kind::Quote));
                    flush(&mut pending);
                    if let Some(parent) = stack.last_mut() {
                        if pending.flatten {
                            if let Some(leaf) = pending.block.leaf.take() {
                                parent.block.children.push(Block {
                                    leaf: Some(leaf),
                                    kind: Kind::Paragraph,
                                    children: Vec::new(),
                                    ..pending.block
                                });
                            } else {
                                parent
                                    .block
                                    .children
                                    .extend(std::mem::take(&mut pending.block.children));
                            }
                        } else {
                            parent.block.children.push(pending.block);
                        }
                    } else {
                        roots.push(pending.block);
                    }
                }
            }
            Event::Start(Tag::Strong) => inline.bold += 1,
            Event::End(TagEnd::Strong) => inline.bold = inline.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => inline.italic += 1,
            Event::End(TagEnd::Emphasis) => inline.italic = inline.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => inline.strike += 1,
            Event::End(TagEnd::Strikethrough) => inline.strike = inline.strike.saturating_sub(1),
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            }) => {
                inline.in_link += 1;
                inline.group += 1;
                let suppressed =
                    inline.suppress_links || (!inline.urls.is_empty() && inline.url.is_none());
                inline.urls.push((
                    inline.url.clone(),
                    inline.verbatim_link,
                    inline.suppress_links,
                ));
                inline.verbatim_link = matches!(
                    link_type,
                    pulldown_cmark::LinkType::Autolink | pulldown_cmark::LinkType::Email
                );
                let resolved = dest_url.as_ref();
                inline.url = (!suppressed && !resolved.is_empty()).then(|| resolved.to_owned());
                inline.suppress_links = suppressed || inline.url.is_none();
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                if inline.urls.is_empty() {
                    inline.group += 1;
                }
                let suppressed =
                    inline.suppress_links || (!inline.urls.is_empty() && inline.url.is_none());
                inline.urls.push((
                    inline.url.clone(),
                    inline.verbatim_link,
                    inline.suppress_links,
                ));
                if inline.in_link == 0 && inline.urls.len() == 1 {
                    let resolved = dest_url.as_ref();
                    inline.url = (!resolved.is_empty()).then(|| resolved.to_owned());
                }
                if suppressed {
                    inline.url = None;
                }
                inline.suppress_links = suppressed || inline.url.is_none();
            }
            Event::End(TagEnd::Link) => {
                inline.in_link = inline.in_link.saturating_sub(1);
                (inline.url, inline.verbatim_link, inline.suppress_links) =
                    inline.urls.pop().unwrap_or_default();
                inline.group += 1;
            }
            Event::End(TagEnd::Image) => {
                (inline.url, inline.verbatim_link, inline.suppress_links) =
                    inline.urls.pop().unwrap_or_default();
                if inline.urls.is_empty() {
                    inline.group += 1;
                }
            }
            Event::Text(ref text) | Event::Html(ref text) | Event::InlineHtml(ref text) => {
                if let Some(pending) = stack.last_mut() {
                    let code = matches!(pending.block.kind, Kind::Code(_));
                    let html =
                        matches!(event, Event::Html(_) | Event::InlineHtml(_)) || pending.html;
                    let decode = !code && !html && !inline.verbatim_link;
                    if pieces.is_empty() {
                        map_event(pending, text, source, range.clone(), base, code, decode);
                    } else {
                        for (piece, piece_range) in &pieces {
                            map_event(
                                pending,
                                piece,
                                source,
                                piece_range.clone(),
                                base,
                                code,
                                decode,
                            );
                        }
                    }
                    if html {
                        pending.text =
                            std::mem::take(&mut pending.text).span(inline.span(text, false));
                        pending
                            .groups
                            .push((pending.text.plain_text().len(), inline.group));
                    } else {
                        inline.push(&mut pending.text, text, code, &mut pending.groups);
                    }
                }
            }
            Event::Code(text) => {
                if let Some(pending) = stack.last_mut() {
                    let text = map_code_span(pending, &text, source, range, &prefixes);
                    inline.push(&mut pending.text, &text, true, &mut pending.groups);
                }
            }
            Event::SoftBreak => {
                if let Some(pending) = stack.last_mut() {
                    let at = pending.text.plain_text().len();
                    pending
                        .mapping
                        .push((at..at + 1, base + range.start..base + range.end));
                    pending.trailing_cr = false;
                    inline.push(&mut pending.text, " ", false, &mut pending.groups);
                }
            }
            Event::HardBreak => {
                if let Some(pending) = stack.last_mut() {
                    map_event(pending, "\n", source, range.clone(), base, false, false);
                    inline.push(&mut pending.text, "\n", false, &mut pending.groups);
                }
            }
            Event::TaskListMarker(checked) => {
                if let Some(item) = stack
                    .iter_mut()
                    .rev()
                    .find(|pending| matches!(pending.block.kind, Kind::Item))
                {
                    item.block.task = Some(checked);
                }
            }
            _ => {}
        }
    }
    roots
}

/// Walk the parser's shown text and the delimited source together. Newlines
/// consume one shown space (two in pulldown's CRLF output); continuation
/// prefixes belong to that space, rather than the following character.
fn map_code_span(
    pending: &mut Pending,
    text: &str,
    source: &str,
    range: Range<usize>,
    prefixes: &[Continuation],
) -> String {
    let raw = &source[range.clone()];
    let ticks = raw.bytes().take_while(|byte| *byte == b'`').count();
    let body = &raw[ticks..raw.len().saturating_sub(ticks)];
    let trimmed = body.starts_with([' ', '\r', '\n'])
        && body.ends_with([' ', '\r', '\n'])
        && text.chars().any(|ch| ch != ' ');
    let mut at = ticks;
    if trimmed {
        at += if raw[at..].starts_with("\r\n") { 2 } else { 1 };
        if body.starts_with(['\r', '\n']) {
            at = code_prefix_end(raw, at, prefixes);
        }
    }
    // Pulldown drops one edge space after replacing CR and LF separately.
    // Drop the other half of an edge CRLF when normalizing it to one break.
    let mut text = text;
    if trimmed && body.starts_with("\r\n") {
        text = text.strip_prefix(' ').unwrap_or(text);
    }
    if trimmed && body.ends_with("\r\n") {
        text = text.strip_suffix(' ').unwrap_or(text);
    }
    let mut shown = text.chars().peekable();
    let mut output = String::with_capacity(text.len());
    let offset = pending.text.plain_text().len();
    while let Some(ch) = shown.next() {
        let start = at;
        let rest = &raw[at..];
        if ch == ' ' && rest.starts_with(['\r', '\n']) {
            let crlf = rest.starts_with("\r\n");
            at += if crlf { 2 } else { 1 };
            if crlf && shown.peek() == Some(&' ') {
                shown.next();
            }
            at = code_prefix_end(raw, at, prefixes);
        } else {
            // In table code, pulldown removes the backslash before a pipe;
            // a NUL is shown as a replacement character. Consume source
            // characters, whose UTF-8 lengths can differ from the shown one.
            if ch == '|' && raw[at..].starts_with("\\|") {
                at += 1;
            }
            at += raw[at..].chars().next().map_or(0, char::len_utf8);
        }
        let visible = offset + output.len();
        output.push(ch);
        pending.mapping.push((
            visible..offset + output.len(),
            range.start + start..range.start + at,
        ));
    }
    pending.trailing_cr = false;
    output
}

fn item_indent(raw: &str) -> usize {
    let leading = raw
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let marker = leading
        + raw[leading..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count()
        + 1;
    let mut columns = raw[..marker.min(raw.len())]
        .bytes()
        .fold(0, |column, byte| {
            column + if byte == b'\t' { 4 - column % 4 } else { 1 }
        });
    let marker_columns = columns;
    for byte in raw[marker.min(raw.len())..].bytes() {
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4 - columns % 4,
            _ => break,
        }
        if columns - marker_columns > 4 {
            return marker_columns + 1;
        }
    }
    columns.max(marker_columns + 1)
}

/// Follow the container order, stopping at a missing lazy-continuation
/// prefix. Content spaces are consumed only after these structural columns.
fn code_prefix_end(raw: &str, mut at: usize, prefixes: &[Continuation]) -> usize {
    for prefix in prefixes {
        let saved = at;
        let wanted = match prefix {
            Continuation::Quote => 3,
            Continuation::Indent(width) => *width,
        };
        let mut columns = 0;
        while columns < wanted {
            match raw.as_bytes().get(at) {
                Some(b' ') => columns += 1,
                Some(b'\t') => columns += 4 - columns % 4,
                _ => break,
            }
            at += 1;
        }
        match prefix {
            Continuation::Quote => {
                if raw.as_bytes().get(at) != Some(&b'>') {
                    return saved;
                }
                at += 1;
                if matches!(raw.as_bytes().get(at), Some(b' ' | b'\t')) {
                    at += 1;
                }
            }
            Continuation::Indent(_) if columns < wanted => return saved,
            _ => {}
        }
    }
    at
}

fn map_event(
    pending: &mut Pending,
    text: &str,
    source: &str,
    range: Range<usize>,
    base: usize,
    code: bool,
    decode_entities: bool,
) {
    let raw = &source[range.clone()];
    let substituted = decode_entities && text != raw;
    let mut consumed = 0;
    let mut visible = pending
        .mapping
        .last()
        .map_or(pending.text.plain_text().len(), |(visible, _)| visible.end);
    if code {
        pending.trailing_cr = false;
    }
    for ch in text.chars() {
        let start = consumed;
        if !substituted {
            let found = raw[consumed..]
                .find(ch)
                .map_or(consumed, |at| consumed + at);
            consumed = (found + ch.len_utf8()).min(raw.len());
            while !raw.is_char_boundary(consumed) {
                consumed += 1;
            }
        }
        let mut length = ch.len_utf8();
        if !code && matches!(ch, '\r' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            length = 1;
        }
        let original = if substituted {
            base + range.start..base + range.end
        } else {
            base + range.start + start..base + range.start + consumed
        };
        if !code && pending.trailing_cr && ch == '\n' {
            if let Some((_, previous)) = pending.mapping.last_mut() {
                previous.end = original.end;
            }
            pending.trailing_cr = false;
            continue;
        }
        pending.trailing_cr = !code && ch == '\r';
        pending.mapping.push((visible..visible + length, original));
        visible += length;
    }
}

fn flush(pending: &mut Pending) {
    if pending.text.plain_text().is_empty() && !matches!(pending.block.kind, Kind::Code(_)) {
        pending.text_source = None;
        pending.trailing_cr = false;
        return;
    }
    let code = matches!(pending.block.kind, Kind::Code(_));
    let mut content = std::mem::take(&mut pending.text);
    if code || pending.html {
        let value = content.plain_text();
        content = RichText::new().span_verbatim(if code {
            Span::new(SharedString::new(value.strip_suffix('\n').unwrap_or(value))).code()
        } else {
            Span::new(SharedString::new(value.strip_suffix('\n').unwrap_or(value)))
        });
    }
    let heading = if let Kind::Heading(level) = pending.block.kind {
        level
    } else {
        0
    };
    if heading == 6 {
        content = content.color(TextColor::Muted);
    }
    let mut mapping = std::mem::take(&mut pending.mapping);
    mapping.retain(|(visible, _)| visible.end <= content.plain_text().len());
    let mut links: Vec<crate::rich_text::RichTextLink> = Vec::new();
    let mut last_group = None;
    let mut group_cursor = 0;
    for link in content.links(usize::MAX) {
        while pending
            .groups
            .get(group_cursor)
            .is_some_and(|(end, _)| *end <= link.range.start)
        {
            group_cursor += 1;
        }
        let group = pending.groups.get(group_cursor).map(|(_, group)| *group);
        if let Some(previous) = links.last_mut()
            && last_group == group
            && previous.url == link.url
            && previous.range.end == link.range.start
        {
            previous.range.end = link.range.end;
        } else {
            links.push(link);
        }
        last_group = group;
    }
    for link in &mut links {
        link.label = SharedString::new(&content.plain_text()[link.range.clone()]);
    }
    let own_source =
        if matches!(pending.block.kind, Kind::Item) && !pending.block.children.is_empty() {
            pending.text_source.unwrap_or(pending.block.source)
        } else {
            pending.block.source
        };
    pending.text_source = None;
    pending.trailing_cr = false;
    let mut leaf = Rc::new(Leaf {
        key: pending.block.key,
        source: own_source,
        start: 0,
        value: SharedString::new(content.plain_text()),
        content: if pending.block.quoted {
            content.color(TextColor::Muted)
        } else {
            content
        },
        heading,
        code,
        muted: pending.block.quoted,
        cache: RefCell::default(),
        style: RefCell::default(),
        final_width: Cell::new(None),
        frame: RefCell::default(),
        clip: Cell::new(None),
        runs: RefCell::default(),
        focus: RefCell::default(),
        align: Cell::new(TextAlign::Left),
        source_map: mapping,
        links,
    });
    if matches!(pending.block.kind, Kind::Item) {
        let key = crate::a11y_producer::synthetic(
            gpui::accesskit::NodeId(leaf.key),
            ("paragraph", pending.block.children.len()),
        )
        .0;
        Rc::get_mut(&mut leaf).unwrap().key = key;
        pending.block.children.push(Block {
            key,
            source: own_source,
            range: 0..0,
            kind: Kind::Paragraph,
            children: Vec::new(),
            leaf: Some(leaf),
            task: None,
            quoted: pending.block.quoted,
        });
    } else {
        pending.block.leaf = Some(leaf);
    }
}

impl Leaf {
    fn row_shift(&self, bounds: Bounds<Pixels>, layout: &Layout, row: usize) -> Pixels {
        let extra = (bounds.size.width - layout.row_width(row)).max(Pixels::ZERO);
        match self.align.get() {
            TextAlign::Center => extra / 2.,
            TextAlign::Right => extra,
            TextAlign::Left => Pixels::ZERO,
        }
    }

    pub fn hit(
        &self,
        mut position: Point<Pixels>,
    ) -> Option<(usize, crate::text_area::layout::Affinity)> {
        let frame = self.frame.borrow();
        let (bounds, layout) = frame.as_ref()?;
        let row = (((position.y - bounds.top()) / layout.line_height()).max(0.) as usize)
            .min(layout.row_count().saturating_sub(1));
        position.x -= self.row_shift(*bounds, layout, row);
        Some(layout.hit(
            bounds.origin,
            position,
            &crate::text_input::editing::Boundaries::new(self.content.plain_text()),
        ))
    }

    pub fn fragments(
        &self,
        range: Range<usize>,
        hard_breaks: bool,
        pointer: bool,
    ) -> Vec<Bounds<Pixels>> {
        let frame = self.frame.borrow();
        let Some((bounds, layout)) = frame.as_ref() else {
            return Vec::new();
        };
        layout
            .row_fragments(bounds.origin, range, 0..layout.row_count(), hard_breaks)
            .filter(|(row, _)| !pointer || layout.row_is_forward(*row))
            .map(|(row, mut rect)| {
                rect.origin.x += self.row_shift(*bounds, layout, row);
                if pointer && let Some(clip) = self.clip.get() {
                    rect = rect.intersect(&clip);
                }
                rect
            })
            .filter(|rect| rect.size.width > Pixels::ZERO && rect.size.height > Pixels::ZERO)
            .collect()
    }
}

impl Block {
    pub fn ensure_scrolls(&self, state: &mut HashMap<u64, super::BlockState>) {
        if matches!(self.kind, Kind::Code(_) | Kind::Table(_)) {
            state
                .entry(self.key)
                .or_default()
                .scroll
                .get_or_insert_with(Default::default);
        }
        for child in &self.children {
            child.ensure_scrolls(state);
        }
    }

    pub fn has_text(&self) -> bool {
        self.leaf
            .as_ref()
            .is_some_and(|leaf| !leaf.content.plain_text().is_empty())
            || self.children.iter().any(Self::has_text)
    }

    pub fn project(&mut self, output: &mut String) {
        self.range.start = output.len();
        if let Some(leaf) = &mut self.leaf {
            let leaf = Rc::get_mut(leaf).expect("newly parsed leaf");
            leaf.start = output.len();
            output.push_str(leaf.content.plain_text());
        }
        let separator = match self.kind {
            Kind::List(_) | Kind::Table(_) => "\n",
            Kind::Row => "\t",
            _ => "\n\n",
        };
        let mut seen = self
            .leaf
            .as_ref()
            .is_some_and(|leaf| !leaf.content.plain_text().is_empty());
        for child in self.children.iter_mut() {
            let text = child.has_text() || matches!(self.kind, Kind::Row);
            if seen && text {
                output.push_str(
                    if matches!(self.kind, Kind::Item) && matches!(child.kind, Kind::List(_)) {
                        "\n"
                    } else {
                        separator
                    },
                );
            }
            child.project(output);
            seen |= text;
        }
        self.range.end = output.len();
    }

    pub fn leaves(&self, leaves: &mut Vec<Rc<Leaf>>) {
        leaves.extend(self.leaf.clone());
        for child in &self.children {
            child.leaves(leaves);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_url_survives_entity_event_boundaries() {
        let blocks = parse("Visit https://example.com/a?x=1&amp;y=2.", 1);
        let links = &blocks[0].leaf.as_ref().unwrap().links;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url.as_str(), "https://example.com/a?x=1&y=2");
    }

    #[test]
    fn nested_image_keeps_its_enclosing_image_link() {
        let blocks = parse("![a ![b](v) c](u)", 1);
        let leaf = blocks[0].leaf.as_ref().unwrap();
        assert_eq!(leaf.links.len(), 1);
        assert_eq!(leaf.links[0].label.as_ref(), "a b c");
        assert_eq!(leaf.links[0].url.as_ref(), "u");
    }

    #[test]
    fn empty_image_destination_suppresses_links_in_its_alt_text() {
        let blocks = parse("![[a](u)]()", 1);
        let leaf = blocks[0].leaf.as_ref().unwrap();
        assert_eq!(leaf.value.as_ref(), "a");
        assert!(leaf.links.is_empty());
    }

    #[test]
    fn code_entity_spelling_keeps_literal_source_ranges() {
        let blocks = parse("```\n&amp;\n```", 1);
        let leaf = blocks[0].leaf.as_ref().unwrap();
        assert_eq!(leaf.value.as_ref(), "&amp;");
        assert_eq!(leaf.source_map[0], (0..1, 4..5));
        assert_eq!(leaf.source_map[1], (1..2, 5..6));
    }

    #[test]
    fn code_removes_only_one_final_lf_and_preserves_the_blank_last_line() {
        let mut blocks = parse("```\na\n\n```", 1);
        let mut plain = String::new();
        blocks[0].project(&mut plain);
        assert_eq!(plain, "a\n");
    }
}
