use crate::{LabelSize, Space, TextColor, Tooltip, code_font, ui_font, ui_font_size};
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, ContentMask, CursorStyle, DispatchPhase,
    Div, Element, ElementId, FocusHandle, FontStyle, FontWeight, Global, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyboardButton, LayoutId, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, ShapedLine, SharedString, Size,
    Stateful, StatefulInteractiveElement, StrikethroughStyle, Style, Styled, TextAlign, TextRun,
    Window, WindowId,
    accesskit::{Action, Node, NodeId, Role, Tree, TreeId, TreeUpdate},
    div, point,
    prelude::FluentBuilder,
    px, size,
};
use std::{
    cell::Cell,
    collections::HashMap,
    hash::{Hash, Hasher},
    ops::Range,
    rc::{Rc, Weak},
};
use theme::ActiveTheme;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

type LinkOpener = Rc<dyn Fn(&str, &App) -> Result<(), String>>;
pub(crate) type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;
const ELLIPSIS: &str = "…"; // ui-rules: punctuation for truncated text

struct DefaultLinkOpener(LinkOpener);
impl Global for DefaultLinkOpener {}

/// Registers the application's checked URL opener.
pub fn set_link_opener(cx: &mut App, open: impl Fn(&str, &App) -> Result<(), String> + 'static) {
    cx.set_global(DefaultLinkOpener(Rc::new(open)));
}

pub(crate) fn activate(
    url: &str,
    via: &'static str,
    handler: Option<&OnLink>,
    window: &mut Window,
    cx: &mut App,
) {
    let _group = tracing::info_span!("rich-text-link-open", via).entered();
    if let Some(handler) = handler {
        handler(url, window, cx);
        tracing::debug!("activated");
    } else if let Some(opener) = cx.try_global::<DefaultLinkOpener>() {
        if (opener.0)(url, cx).is_ok() {
            tracing::debug!("activated");
        }
    } else {
        tracing::info!(reason = "no link opener registered", "refused");
    }
}

/// A piece of inline text with composable styles.
#[derive(Clone)]
pub struct Span {
    text: SharedString,
    bold: bool,
    italic: bool,
    strikethrough: bool,
    code: bool,
    color: Option<TextColor>,
    url: Option<SharedString>,
}

impl Span {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
            strikethrough: false,
            code: false,
            color: None,
            url: None,
        }
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn bold_italic(self) -> Self {
        self.bold().italic()
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.color = Some(color);
        self
    }

    pub fn link(mut self, url: impl Into<SharedString>) -> Self {
        self.url = Some(url.into());
        self
    }

    fn run(&self, base_color: TextColor, cx: &App) -> TextRun {
        let mut font = if self.code {
            code_font(cx)
        } else {
            ui_font(cx)
        };
        if self.bold {
            font.weight = FontWeight::BOLD;
        }
        if self.italic {
            font.style = FontStyle::Italic;
        }
        let color = self
            .color
            .unwrap_or(if self.url.is_some() {
                TextColor::Accent
            } else {
                base_color
            })
            .hsla(cx);
        TextRun {
            len: self.text.len(),
            font,
            color,
            background_color: self.code.then(|| cx.theme().colors().element_background),
            underline: None,
            strikethrough: self.strikethrough.then(|| StrikethroughStyle {
                color: Some(color),
                thickness: px(1.), // ui-rules: 1 px text strikethrough
            }),
        }
    }
}

/// Styled inline text with optional keyboard-accessible links and line clamping.
#[derive(Clone)]
pub struct RichText {
    id: Option<ElementId>,
    location: &'static core::panic::Location<'static>,
    spans: Vec<Span>,
    text: String,
    size: LabelSize,
    color: TextColor,
    max_lines: Option<usize>,
    on_link: Option<OnLink>,
    trailing_cr: bool,
}

impl Default for RichText {
    #[track_caller]
    fn default() -> Self {
        Self {
            id: None,
            location: core::panic::Location::caller(),
            spans: Vec::new(),
            text: String::new(),
            size: LabelSize::default(),
            color: TextColor::default(),
            max_lines: None,
            on_link: None,
            trailing_cr: false,
        }
    }
}

/// A visible link, indexed by UTF-8 bytes into the laid-out text.
pub struct RichTextLink {
    pub range: Range<usize>,
    pub label: SharedString,
    pub url: SharedString,
}

/// The visible text, styling and links after wrapping and clamping.
pub struct RichTextLayout {
    pub text: String,
    pub runs: Vec<TextRun>,
    pub links: Vec<RichTextLink>,
    pub line_count: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code, reason = "used by the printing part in development")]
pub(crate) struct SpanSnapshot {
    pub range: Range<usize>,
    pub style: SpanStyle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code, reason = "used by the printing part in development")]
pub(crate) struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: bool,
}

impl From<&Span> for SpanStyle {
    fn from(span: &Span) -> Self {
        Self {
            bold: span.bold,
            italic: span.italic,
            strikethrough: span.strikethrough,
            code: span.code,
            link: span.url.is_some(),
        }
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
impl RichText {
    pub(crate) fn into_markdown_parts(self) -> (Vec<Span>, String, bool) {
        (self.spans, self.text, self.trailing_cr)
    }

    pub(crate) fn from_markdown_parts(parts: (Vec<Span>, String, bool)) -> Self {
        Self {
            spans: parts.0,
            text: parts.1,
            trailing_cr: parts.2,
            ..Self::default()
        }
    }
    /// Uses the construction site for keyboard focus identity. Assign an
    /// explicit ID when creating multiple rich texts at the same call site.
    #[track_caller]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn size(mut self, size: LabelSize) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.color = color;
        self
    }

    pub fn truncate(self) -> Self {
        self.max_lines(1)
    }

    pub fn max_lines(mut self, n: usize) -> Self {
        self.max_lines = Some(n.max(1));
        self
    }

    pub fn on_link(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_link = Some(Rc::new(handler));
        self
    }

    /// The normalized source and its semantic spans before screen layout.
    #[allow(dead_code, reason = "used by the printing part in development")]
    pub(crate) fn span_snapshot(&self) -> (&str, impl Iterator<Item = SpanSnapshot>) {
        let mut start = 0;
        let spans = self.spans.iter().map(move |span| {
            let end = start + span.text.len();
            let range = start..end;
            start = end;
            SpanSnapshot {
                range,
                style: SpanStyle::from(span),
            }
        });
        (&self.text, spans)
    }

    pub fn span(mut self, mut span: Span) -> Self {
        if span.text.is_empty() {
            return self;
        }
        let mut chars = span.text.chars().peekable();
        if self.trailing_cr {
            chars.next_if_eq(&'\n');
        }
        self.trailing_cr = span.text.ends_with('\r');
        let mut normalized = String::with_capacity(span.text.len());
        while let Some(ch) = chars.next() {
            match ch {
                '\r' => {
                    chars.next_if_eq(&'\n');
                    normalized.push('\n');
                }
                '\u{85}' | '\u{2028}' | '\u{2029}' => normalized.push('\n'),
                ch => normalized.push(ch),
            }
        }
        if !normalized.is_empty() {
            self.text.push_str(&normalized);
            span.text = normalized.into();
            self.spans.push(span);
        }
        self
    }

    pub fn text(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text))
    }

    pub(crate) fn span_verbatim(mut self, span: Span) -> Self {
        if span.text.is_empty() {
            return self;
        }
        self.trailing_cr = false;
        self.text.push_str(&span.text);
        self.spans.push(span);
        self
    }

    pub fn bold(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text).bold())
    }

    pub fn italic(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text).italic())
    }

    pub fn bold_italic(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text).bold_italic())
    }

    pub fn strikethrough(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text).strikethrough())
    }

    pub fn code(self, text: impl Into<SharedString>) -> Self {
        self.span(Span::new(text).code())
    }

    pub fn link(self, label: impl Into<SharedString>, url: impl Into<SharedString>) -> Self {
        self.span(Span::new(label).link(url))
    }

    pub fn plain_text(&self) -> &str {
        &self.text
    }

    pub fn runs(&self, cx: &App) -> Vec<TextRun> {
        self.spans
            .iter()
            .map(|span| span.run(self.color, cx))
            .collect()
    }

    pub(crate) fn links(&self, visible: usize) -> Vec<RichTextLink> {
        let mut start = 0;
        self.spans
            .iter()
            .filter_map(|span| {
                let end = start + span.text.len();
                let range = start..end.min(visible);
                start = end;
                let url = span.url.as_ref()?;
                (!range.is_empty()).then(|| RichTextLink {
                    label: SharedString::new(&span.text[..range.len()]),
                    range,
                    url: url.clone(),
                })
            })
            .collect()
    }

    pub fn layout(&self, width: Pixels, window: &mut Window, cx: &App) -> RichTextLayout {
        self.shape(width, window, cx).layout
    }

    fn shape(&self, width: Pixels, window: &Window, cx: &App) -> ShapedRichText {
        tracing::trace!("laying out rich text");
        let mut text = self.text.clone();
        let mut runs = self.runs(cx);
        let font_size = self.size.rems().to_pixels(ui_font_size(cx));
        let line_height = (font_size * 1.4).ceil();
        let text_system = window.text_system();
        let wrap_width = (self.max_lines != Some(1) && width < Pixels::MAX).then_some(width);
        let paragraphs = text_system
            .shape_text(text.clone().into(), font_size, &runs, wrap_width, None)
            .expect("rich text runs cover the entire text");
        let mut rows = Vec::new();
        let mut wrapped = false;
        let mut offset = 0;
        for paragraph in paragraphs {
            let mut start = offset;
            for boundary in paragraph.wrap_boundaries() {
                let index = offset
                    + paragraph.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix]
                        .index;
                // A font may supply separate glyphs for one grapheme.
                let mut cursor = GraphemeCursor::new(index, text.len(), true);
                let index = if cursor.is_boundary(&text, 0) == Ok(false) {
                    cursor
                        .prev_boundary(&text, 0)
                        .ok()
                        .flatten()
                        .unwrap_or(index)
                } else {
                    index
                };
                if index > start {
                    rows.push(start..index);
                    start = index;
                    wrapped = true;
                }
            }
            let end = offset + paragraph.text.len();
            rows.push(start..end);
            offset = end + 1;
        }

        let shape_row = |text: &str, runs: &[TextRun], range: Range<usize>| {
            text_system.shape_line(
                SharedString::new(&text[range.clone()]),
                font_size,
                &slice_runs(runs, range),
                None,
            )
        };
        let row_limit = self.max_lines.unwrap_or(rows.len());
        let has_more_rows = rows.len() > row_limit;
        let mut lines = Vec::new();
        let mut visible = text.len();
        let mut truncated = false;
        for (index, mut range) in rows.into_iter().take(row_limit).enumerate() {
            let mut line = shape_row(&text, &runs, range.clone());
            if self.max_lines.is_some()
                && (line.width() > width || (index + 1 == row_limit && has_more_rows))
            {
                // Reshaping a wrapped fragment can change its advances. Cut at
                // the first row that cannot fit, keeping the preceding rows.
                tracing::trace!("clamping rich text");
                let ellipsis = Span::new(ELLIPSIS).run(self.color, cx);
                let row = &text[range.clone()];
                let candidates: Vec<_> = row
                    .grapheme_indices(true)
                    .map(|(byte, _)| byte)
                    .chain(std::iter::once(row.len()))
                    .collect();
                let fit = candidates.partition_point(|&length| {
                    let row_text = format!("{}{ELLIPSIS}", &row[..length]);
                    let mut row_runs = slice_runs(&runs, range.start..range.start + length);
                    row_runs.push(ellipsis.clone());
                    text_system
                        .shape_line(row_text.into(), font_size, &row_runs, None)
                        .width()
                        <= width
                });
                visible = range.start + candidates[fit.saturating_sub(1)];
                text.truncate(visible);
                text.push_str(ELLIPSIS);
                runs = slice_runs(&runs, 0..visible);
                runs.push(ellipsis);
                range.end = text.len();
                line = shape_row(&text, &runs, range.clone());
                truncated = true;
            }
            lines.push(ShapedRow { range, line });
            if truncated {
                break;
            }
        }

        ShapedRichText {
            layout: RichTextLayout {
                text,
                runs,
                links: self.links(visible),
                line_count: lines.len(),
                truncated,
            },
            lines,
            line_height,
            wrapped,
        }
    }

    /// Returns the accessibility subtree of the last rendered test frame.
    #[doc(hidden)]
    pub fn rendered_a11y_tree(
        id: impl Into<ElementId>,
        window: &Window,
        cx: &App,
    ) -> Option<TreeUpdate> {
        Some(RenderedA11y::lookup(id.into(), window, cx)?.tree.clone())
    }

    /// Dispatches an action through the link handler from the last rendered test frame.
    #[doc(hidden)]
    pub fn dispatch_a11y_action(
        id: impl Into<ElementId>,
        node: NodeId,
        action: Action,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(rendered) = RenderedA11y::lookup(id.into(), window, cx) else {
            return false;
        };
        rendered
            .links
            .get(&node)
            .is_some_and(|link| link.dispatch(action, window, cx))
    }

    #[doc(hidden)]
    pub fn debug_a11y_snapshot(
        &self,
        width: Pixels,
        window: &mut Window,
        cx: &App,
    ) -> Option<TreeUpdate> {
        self.id.as_ref()?;
        let layout = self.layout(width, window, cx);
        let root_id = NodeId(1);
        let mut root = Node::new(root_role(&layout));
        if root.role() == Role::Label {
            root.set_value(layout.text.as_str());
        }
        let mut nodes = vec![];
        let plan = if root.role() == Role::Group {
            accessible_pieces(&layout.text, &layout.links, |_| true)
        } else {
            Vec::new()
        };
        for (index, piece) in plan.iter().enumerate() {
            let id = NodeId(index as u64 + 2);
            let node = piece.node(&layout.text, &layout.links);
            root.push_child(id);
            nodes.push((id, node));
        }
        nodes.push((root_id, root));
        Some(TreeUpdate {
            nodes,
            tree: Some(Tree::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: root_id,
        })
    }
}

fn root_role(layout: &RichTextLayout) -> Role {
    if layout.links.is_empty() {
        Role::Label
    } else {
        Role::Group
    }
}

enum AccessiblePiece {
    Text(Range<usize>),
    Link(usize, Range<usize>),
}

impl AccessiblePiece {
    fn node(&self, text: &str, links: &[RichTextLink]) -> Node {
        match self {
            Self::Text(range) => {
                let mut node = Node::new(Role::Label);
                node.set_value(&text[range.clone()]);
                node
            }
            Self::Link(index, range) => {
                let mut node = Node::new(Role::Link);
                write_link_node(&mut node, &text[range.clone()], &links[*index].url);
                node
            }
        }
    }
}

fn accessible_pieces(
    text: &str,
    links: &[RichTextLink],
    visible: impl Fn(usize) -> bool,
) -> Vec<AccessiblePiece> {
    let mut pieces = Vec::new();
    let mut at = 0;
    for (index, link) in links
        .iter()
        .enumerate()
        .filter(|(index, _)| visible(*index))
    {
        let end = link.range.end.min(text.len());
        if link.range.start >= end {
            continue;
        }
        if at < link.range.start {
            pieces.push(AccessiblePiece::Text(at..link.range.start));
        }
        pieces.push(AccessiblePiece::Link(index, link.range.start..end));
        at = end;
    }
    if at < text.len() {
        pieces.push(AccessiblePiece::Text(at..text.len()));
    }
    pieces
}

fn write_link_node(node: &mut Node, label: &str, url: &str) {
    node.set_label(label);
    node.set_url(url);
    node.add_action(Action::Click);
    node.add_action(Action::Focus);
}

fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut start = 0;
    let mut sliced = Vec::new();
    for run in runs {
        if start >= range.end {
            break;
        }
        let end = start + run.len;
        let len = end.min(range.end).saturating_sub(start.max(range.start));
        if len > 0 {
            sliced.push(TextRun { len, ..run.clone() });
        }
        start = end;
    }
    sliced
}

struct ShapedRow {
    range: Range<usize>,
    line: ShapedLine,
}

struct ShapedRichText {
    layout: RichTextLayout,
    lines: Vec<ShapedRow>,
    line_height: Pixels,
    wrapped: bool,
}

impl ShapedRichText {
    fn size(&self, available_width: Pixels) -> Size<Pixels> {
        let natural_width = self
            .lines
            .iter()
            .map(|row| row.line.width())
            .fold(Pixels::ZERO, Pixels::max);
        // Keep the width that produced the line breaks when flex layout asks for
        // our intrinsic size. Rewrapping at the longest row could add another row.
        let width = if self.wrapped {
            available_width
        } else {
            natural_width.min(available_width)
        };
        size(width, self.line_height * self.lines.len())
    }

    fn link_fragments(
        &self,
        link: &RichTextLink,
        visible_rows: &[ShapedRow],
        width: Pixels,
    ) -> Vec<Bounds<Pixels>> {
        visible_rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let start = link.range.start.max(row.range.start);
                let end = link.range.end.min(row.range.end);
                if start >= end {
                    return None;
                }
                let start_x = row.line.x_for_index(start - row.range.start);
                let end_x = row.line.x_for_index(end - row.range.start);
                let left = start_x.min(end_x).max(Pixels::ZERO);
                let right = start_x.max(end_x).min(width);
                let top = self.line_height * index;
                (right > left).then(|| Bounds {
                    origin: point(left, top),
                    size: size(right - left, self.line_height),
                })
            })
            .collect()
    }
}

#[derive(Clone)]
struct LinkA11y {
    url: SharedString,
    focus: FocusHandle,
    handler: Option<OnLink>,
}

impl LinkA11y {
    fn dispatch(&self, action: Action, window: &mut Window, cx: &mut App) -> bool {
        match action {
            Action::Click => activate(&self.url, "a11y", self.handler.as_ref(), window, cx),
            Action::Focus => window.focus(&self.focus, cx),
            _ => return false,
        }
        true
    }
}

struct RenderedA11y {
    tree: TreeUpdate,
    links: HashMap<NodeId, LinkA11y>,
}

#[derive(Default)]
struct RenderedA11yTrees(HashMap<(WindowId, ElementId), Weak<RenderedA11y>>);
impl Global for RenderedA11yTrees {}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
impl RenderedA11y {
    fn new(
        id: NodeId,
        role: Role,
        value: Option<&str>,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) -> Self {
        let mut node = Node::new(role);
        if let Some(value) = value {
            node.set_value(value);
        }
        set_node_bounds(&mut node, bounds, window);
        Self {
            tree: TreeUpdate {
                nodes: vec![(id, node)],
                tree: Some(Tree::new(id)),
                tree_id: TreeId::ROOT,
                focus: id,
            },
            links: HashMap::new(),
        }
    }

    fn push_link(
        &mut self,
        id: NodeId,
        label: &str,
        a11y: &LinkA11y,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) {
        let mut node = Node::new(Role::Link);
        write_link_node(&mut node, label, &a11y.url);
        set_node_bounds(&mut node, bounds, window);
        if a11y.focus.is_focused(window) {
            self.tree.focus = id;
        }
        self.tree.nodes[0].1.push_child(id);
        self.tree.nodes.push((id, node));
        self.links.insert(id, a11y.clone());
    }

    fn lookup(id: ElementId, window: &Window, cx: &App) -> Option<Rc<Self>> {
        cx.try_global::<RenderedA11yTrees>()?
            .0
            .get(&(window.window_handle().window_id(), id))?
            .upgrade()
    }

    fn publish(self, id: ElementId, frame_id: &GlobalElementId, window: &mut Window, cx: &mut App) {
        let tree = Rc::new(self);
        let reference = Rc::downgrade(&tree);
        // GPUI drops unvisited element state when it replaces the rendered frame.
        window.with_element_state(frame_id, |_: Option<Rc<Self>>, _| ((), tree));
        let trees = &mut cx.default_global::<RenderedA11yTrees>().0;
        trees.retain(|_, tree| tree.strong_count() > 0);
        trees.insert((window.window_handle().window_id(), id), reference);
    }
}

fn set_node_bounds(node: &mut Node, bounds: Bounds<Pixels>, window: &Window) {
    let scale = window.scale_factor();
    let coordinate = |value| f64::from(f32::from(value) * scale);
    let bottom_right = bounds.bottom_right();
    node.set_bounds(gpui::accesskit::Rect {
        x0: coordinate(bounds.origin.x),
        y0: coordinate(bounds.origin.y),
        x1: coordinate(bottom_right.x),
        y1: coordinate(bottom_right.y),
    });
}

fn node_id(id: &GlobalElementId) -> NodeId {
    // At the GPUI pin, GlobalElementId writes its cached u64, which is
    // also the AccessKit ID assigned to the corresponding element.
    #[derive(Default)]
    struct PathHash(u64);
    impl Hasher for PathHash {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            self.0 = u64::from_ne_bytes(bytes.try_into().expect("GPUI element ID hash is a u64"));
        }
        fn write_u64(&mut self, value: u64) {
            self.0 = value;
        }
    }
    let mut hash = PathHash::default();
    id.hash(&mut hash);
    NodeId(hash.finish())
}

#[derive(Default)]
struct LinkState {
    focus: Vec<FocusHandle>,
    press: Rc<LinkPress>,
}

#[derive(Default)]
struct LinkPress {
    start: Cell<Option<Point<Pixels>>>,
    dragged: Cell<bool>,
}

#[doc(hidden)]
pub struct RichTextPrepaint {
    text: ShapedRichText,
    overlay: AnyElement,
    press: Rc<LinkPress>,
}

impl Element for RichText {
    type RequestLayoutState = ();
    type PrepaintState = RichTextPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(
            self.id
                .clone()
                .unwrap_or(ElementId::CodeLocation(*self.location)),
        )
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        Some(self.location)
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let content = self.clone();
        let style = Style {
            min_size: size(Pixels::ZERO.into(), Default::default()),
            ..Style::default()
        };
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent | AvailableSpace::MaxContent => Pixels::MAX,
            });
            content.shape(width, window, cx).size(width)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> RichTextPrepaint {
        let text = self.shape(bounds.size.width, window, cx);
        let overlay_id: ElementId = "rich-text-content".into();
        let global_id = global_id.expect("RichText always has an element identity");
        let (focus, press) = window.with_element_state::<LinkState, _>(global_id, |state, _| {
            let mut state = state.unwrap_or_default();
            state
                .focus
                .resize_with(text.layout.links.len(), || cx.focus_handle().tab_stop(true));
            ((state.focus.clone(), state.press.clone()), state)
        });
        let whole_row_count = text
            .lines
            .iter()
            .enumerate()
            .take_while(|(index, _)| text.line_height * (*index + 1) <= bounds.size.height)
            .count();
        let visible_rows = &text.lines[..whole_row_count];
        let fragments: Vec<_> = text
            .layout
            .links
            .iter()
            .map(|link| text.link_fragments(link, visible_rows, bounds.size.width))
            .collect();
        let role = if fragments.iter().any(|boxes| !boxes.is_empty()) {
            Role::Group
        } else {
            Role::Label
        };
        let visible_end = visible_rows.last().map_or(0, |row| row.range.end);
        let value = &text.layout.text[..visible_end];
        let plan = accessible_pieces(value, &text.layout.links, |index| {
            !fragments[index].is_empty()
        });
        let root_value = (role == Role::Label).then_some(value);
        let mut overlay = div()
            .w(bounds.size.width)
            .h(bounds.size.height)
            .relative()
            .id(overlay_id.clone())
            .when(self.id.is_some(), |element| {
                element.role(role).when_some(root_value, |element, value| {
                    element.aria_value(value.to_owned())
                })
            });

        let mut rendered = (self.id.is_some() && cx.is_test()).then(|| {
            let id = window.with_global_id(overlay_id.clone(), |id, _| node_id(id));
            RenderedA11y::new(id, role, root_value, bounds, window)
        });
        for (piece_index, piece) in plan.iter().enumerate() {
            if let AccessiblePiece::Text(_) = piece {
                if role != Role::Group {
                    continue;
                }
                let fragment_id = ElementId::from(format!("text/{piece_index}"));
                let node = piece.node(value, &text.layout.links);
                if let Some(rendered) = &mut rendered {
                    let id = window.with_id(overlay_id.clone(), |window| {
                        window.with_global_id(fragment_id.clone(), |id, _| node_id(id))
                    });
                    let mut node = node.clone();
                    set_node_bounds(&mut node, bounds, window);
                    rendered.tree.nodes[0].1.push_child(id);
                    rendered.tree.nodes.push((id, node));
                }
                overlay = overlay.child(div().id(fragment_id).absolute().size_full().when(
                    self.id.is_some(),
                    |element| {
                        element
                            .role(Role::Label)
                            .a11y_synthetic_children(move |builder| {
                                builder
                                    .parent_node()
                                    .set_value(node.value().unwrap_or_default());
                            })
                    },
                ));
                continue;
            }
            let AccessiblePiece::Link(index, range) = piece else {
                unreachable!()
            };
            let index = *index;
            let link = &text.layout.links[index];
            let boxes = &fragments[index];
            let label = &value[range.clone()];
            for (fragment, hitbox) in boxes.iter().enumerate() {
                // The first fragment owns the link's tab stop and accessibility node.
                let focus = (fragment == 0).then(|| &focus[index]);
                let selector = match &self.id {
                    Some(id) if fragment == 0 => format!("{id}/link/{index}"),
                    Some(id) => format!("{id}/link/{index}/{fragment}"),
                    None => format!("link/{index}/{fragment}"),
                };
                let fragment_id = ElementId::from(selector.clone());
                let a11y = focus.filter(|_| self.id.is_some()).map(|focus| LinkA11y {
                    url: link.url.clone(),
                    focus: focus.clone(),
                    handler: self.on_link.clone(),
                });
                if let (Some(rendered), Some(a11y)) = (&mut rendered, &a11y) {
                    let id = window.with_id(overlay_id.clone(), |window| {
                        window.with_global_id(fragment_id.clone(), |id, _| node_id(id))
                    });
                    rendered.push_link(
                        id,
                        label,
                        a11y,
                        Bounds {
                            origin: bounds.origin + hitbox.origin,
                            size: hitbox.size,
                        },
                        window,
                    );
                }
                let fragment = div()
                    .id(fragment_id)
                    .debug_selector(move || selector)
                    .absolute()
                    .left(hitbox.origin.x)
                    .top(hitbox.origin.y)
                    .w(hitbox.size.width)
                    .h(hitbox.size.height)
                    .when_some(a11y, |element, a11y| {
                        element
                            .role(Role::Link)
                            .a11y_synthetic_children({
                                let label = SharedString::new(label);
                                let url = a11y.url.clone();
                                move |builder| write_link_node(builder.parent_node(), &label, &url)
                            })
                            .on_a11y_action(Action::Click, {
                                let a11y = a11y.clone();
                                move |_, window, cx| {
                                    a11y.dispatch(Action::Click, window, cx);
                                }
                            })
                            .on_a11y_action(Action::Focus, move |_, window, cx| {
                                a11y.dispatch(Action::Focus, window, cx);
                            })
                    });
                overlay = overlay.child(self.link_fragment(
                    link,
                    fragment,
                    focus,
                    press.clone(),
                    window,
                    cx,
                ));
            }
        }
        if let (Some(rendered), Some(id)) = (rendered, self.id.clone()) {
            rendered.publish(id, global_id, window, cx);
        }
        let mut overlay = overlay.into_any_element();
        overlay.layout_as_root(bounds.size.into(), window, cx);
        overlay.prepaint_at(bounds.origin, window, cx);
        RichTextPrepaint {
            text,
            overlay,
            press,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut RichTextPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        tracing::trace!("painting rich text");
        let height = state.text.line_height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (index, row) in state.text.lines.iter().enumerate() {
                let origin = bounds.origin + point(Pixels::ZERO, height * index);
                let _ =
                    row.line
                        .paint_background(origin, height, TextAlign::Left, None, window, cx);
                let _ = row
                    .line
                    .paint(origin, height, TextAlign::Left, None, window, cx);
            }
        });
        state.overlay.paint(window, cx);

        if !state.text.layout.links.is_empty() {
            let threshold = Space::S4.px(window, cx);
            let press = state.press.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    press.start.set(None);
                }
            });
            let press = state.press.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                if phase == DispatchPhase::Capture
                    && event.pressed_button == Some(MouseButton::Left)
                    && let Some(start) = press.start.get()
                    && moved_past(start, event.position, threshold)
                    && !press.dragged.replace(true)
                {
                    tracing::trace!("link drag");
                }
            });
        }
    }
}

pub(crate) fn moved_past(from: Point<Pixels>, to: Point<Pixels>, threshold: Pixels) -> bool {
    let delta = to - from;
    delta.x.abs() > threshold || delta.y.abs() > threshold
}

impl RichText {
    fn link_fragment(
        &self,
        link: &RichTextLink,
        fragment: Stateful<Div>,
        focus: Option<&FocusHandle>,
        press: Rc<LinkPress>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let threshold = Space::S4.px(window, cx);
        let mut fragment = style_link(fragment, &link.url, cx)
            .on_mouse_down(MouseButton::Left, {
                let press = press.clone();
                move |event, _, _| {
                    press.start.set(Some(event.position));
                    press.dragged.set(false);
                }
            })
            .on_click({
                let handler = self.on_link.clone();
                let url = link.url.clone();
                move |event, window, cx| {
                    let via = match event {
                        ClickEvent::Mouse(mouse)
                            if !press.dragged.get()
                                && !moved_past(
                                    mouse.down.position,
                                    mouse.up.position,
                                    threshold,
                                ) =>
                        {
                            "click"
                        }
                        ClickEvent::Touch(_) => "click",
                        ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter => "key",
                        _ => return,
                    };
                    activate(&url, via, handler.as_ref(), window, cx);
                }
            });
        if let Some(focus) = focus {
            fragment = fragment.track_focus(focus).when(
                focus.is_focused(window) && window.last_input_was_keyboard(),
                |element| element.child(crate::checkbox::control_row_focus_ring(cx)),
            );
        }
        fragment
    }
}

pub(crate) fn style_link(fragment: Stateful<Div>, url: &SharedString, cx: &App) -> Stateful<Div> {
    let underline = TextColor::Accent.hsla(cx);
    fragment
        .cursor(CursorStyle::PointingHand)
        .hover(move |style| style.border_b_1().border_color(underline))
        .on_hover(|hovered, _, _| tracing::trace!(hovered, "link hover"))
        .tooltip(Tooltip::text_with_private_selector(
            url.clone(),
            Some("yard-rich-text-link-tooltip"),
        ))
}

pub(crate) mod selectable;
pub use selectable::SelectableRichText;
