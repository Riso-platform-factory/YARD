//! Read-only, streaming Markdown documents.
mod model;
mod view;

use crate::{
    Menu, Space,
    rich_text::{OnLink, activate, moved_past, selectable::copy_to_clipboard},
    text_area::layout::{Affinity, Layout, Motion},
    text_input::editing::{Boundaries, Selection},
};
use gpui::{
    accesskit::{NodeId, TextPosition, TextSelection},
    *,
};
use model::{Block, Leaf};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use unicode_segmentation::GraphemeCursor;

type ExtendMenu = Box<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;

type SourceIndex = std::sync::Arc<Vec<model::background::SourceLeaf>>;
type Signatures = std::sync::Arc<HashMap<u64, model::background::Signature>>;
type RetiredParse = (SourceIndex, Signatures);

/// Keep the layout used for hit testing with the document position.
struct Hit {
    leaf: Rc<Leaf>,
    layout: Rc<Layout>,
    offset: usize,
    affinity: Affinity,
}

impl Hit {
    fn word_range(&self) -> std::ops::Range<usize> {
        let start = self.leaf.start;
        let word = self.layout.word_range(
            &Boundaries::new(self.leaf.content.plain_text()),
            self.offset - start,
        );
        start + word.start..start + word.end
    }

    fn block_range(&self) -> std::ops::Range<usize> {
        let start = self.leaf.start;
        if self.leaf.code {
            let line = self.layout.line_range(self.offset - start);
            start + line.start..start + line.end
        } else {
            start..start + self.leaf.content.plain_text().len()
        }
    }
}

#[derive(Default)]
struct BlockState {
    id: Option<NodeId>,
    bounds: Option<Bounds<Pixels>>,
    scroll: Option<ScrollHandle>,
    copy_focus: Option<FocusHandle>,
    hovered: bool,
}

struct Press {
    start: Point<Pixels>,
    link: Option<(usize, usize)>,
}

/// A selectable, read-only CommonMark document whose parent owns vertical scrolling.
pub struct Markdown {
    source: std::sync::Arc<String>,
    plain: String,
    blocks: Vec<Block>,
    leaves: Vec<Rc<Leaf>>,
    // A text index: empty code blocks have structure and a copy
    // button, but can never own a text position.
    text_leaves: Vec<Rc<Leaf>>,
    label: SharedString,
    focus: FocusHandle,
    on_link: Option<OnLink>,
    menu_enabled: bool,
    extensions: Vec<ExtendMenu>,
    selection: Selection,
    preferred_x: Option<Pixels>,
    press: Option<Press>,
    generation: u64,
    installed_generation: u64,
    #[cfg(any(test, feature = "test-support"))]
    laid_out: Rc<Cell<usize>>,
    state: Rc<RefCell<HashMap<u64, BlockState>>>,
    pointer: Option<Point<Pixels>>,
    autoscroll: Option<Task<()>>,
    reveal: Cell<bool>,
    source_leaves: SourceIndex,
    retired: Vec<RetiredParse>,
    pending_parse: Option<Task<()>>,
    reparse: Option<(tracing::Span, &'static str)>,
    #[cfg(any(test, feature = "test-support"))]
    parses_run: usize,
    signatures: std::sync::Arc<HashMap<u64, model::background::Signature>>,
}

impl Markdown {
    pub fn new(text: impl AsRef<str>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            source: Default::default(),
            plain: String::new(),
            blocks: Vec::new(),
            leaves: Vec::new(),
            text_leaves: Vec::new(),
            label: "".into(),
            focus: cx.focus_handle().tab_stop(true),
            on_link: None,
            menu_enabled: true,
            extensions: Vec::new(),
            selection: Selection::default(),
            preferred_x: None,
            press: None,
            generation: 0,
            installed_generation: 0,
            #[cfg(any(test, feature = "test-support"))]
            laid_out: Rc::default(),
            state: Rc::default(),
            pointer: None,
            autoscroll: None,
            reveal: Cell::new(false),
            retired: Vec::new(),
            source_leaves: Default::default(),
            pending_parse: None,
            reparse: None,
            #[cfg(any(test, feature = "test-support"))]
            parses_run: 0,
            signatures: Default::default(),
        };
        this.set_text(text, cx);
        this
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn on_link(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_link = Some(Rc::new(handler));
        self
    }
    pub fn context_menu(mut self, enabled: bool) -> Self {
        self.menu_enabled = enabled;
        self
    }
    pub fn extend_context_menu(
        mut self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.extensions.push(Box::new(build));
        self
    }
    pub fn text(&self) -> &str {
        &self.source
    }
    pub fn plain_text(&self) -> &str {
        &self.plain
    }
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn blocks_laid_out(&self) -> usize {
        self.laid_out.get()
    }
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn bounds_for_bytes(&self, range: std::ops::Range<usize>) -> Vec<Bounds<Pixels>> {
        self.text_leaves
            .iter()
            .filter_map(|leaf| {
                let leaf_end = leaf.start + leaf.value.len();
                let start = range.start.max(leaf.start);
                let end = range.end.min(leaf_end);
                (start < end)
                    .then(|| leaf.fragments(start - leaf.start..end - leaf.start, false, false))
            })
            .flatten()
            .collect()
    }

    pub fn set_text(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        self.pending_parse = None;
        self.reparse = None;
        self.generation += 1;
        self.source = std::sync::Arc::new(text.as_ref().to_owned());
        if !self.selection.selection().is_empty() {
            cx.notify();
        }
        self.selection = Selection::default();
        self.parse("set-text", tracing::Span::current(), cx);
    }
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn parses_run(&self) -> usize {
        self.parses_run
    }
    pub fn append(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        let chunk = text.as_ref();
        tracing::trace!(
            bytes = chunk.len(),
            parse_running = self.pending_parse.is_some(),
            "append"
        );
        std::sync::Arc::make_mut(&mut self.source).push_str(chunk);
        self.parse("append", tracing::Span::current(), cx);
    }
    fn parse(&mut self, reason: &'static str, caller_span: tracing::Span, cx: &mut Context<Self>) {
        use tracing::Instrument;
        if self.source.is_empty() {
            self.pending_parse = None;
            self.reparse = None;
            let parsed =
                model::background::parse(&self.source, self.generation, &HashMap::new(), reason);
            self.install(parsed, cx);
            return;
        }
        if self.pending_parse.is_some() {
            self.reparse = Some((caller_span, reason));
            return;
        }
        let source = self.source.clone();
        let generation = self.generation;
        let previous = if generation == self.installed_generation {
            self.signatures.clone()
        } else {
            Default::default()
        };
        let retired = std::mem::take(&mut self.retired);
        let dispatcher = tracing::dispatcher::get_default(Clone::clone);
        let task = cx.background_spawn(
            async move {
                drop(retired);
                tracing::dispatcher::with_default(&dispatcher, || {
                    model::background::parse(&source, generation, &previous, reason)
                })
            }
            .instrument(caller_span),
        );
        self.pending_parse = Some(cx.spawn(async move |this, cx| {
            let parsed = task.await;
            // Fails only when the view or window has gone.
            this.update(cx, |this, cx| {
                let restore = (parsed.generation == this.installed_generation).then(|| {
                    let anchor = this.selection.anchor();
                    let cursor = this.selection.cursor();
                    let owner =
                        source_leaf_at_offset(&this.source_leaves, anchor.min(cursor), false)
                            .map(|leaf| leaf.source);
                    let starts: HashMap<_, _> = parsed
                        .source_leaves
                        .iter()
                        .filter(|leaf| leaf.unchanged)
                        .map(|leaf| (leaf.key, leaf.start))
                        .collect();
                    let preserved = |offset, end| {
                        let leaf = source_leaf_at_offset(&this.source_leaves, offset, end)?;
                        starts
                            .get(&leaf.key)
                            .map(|start| start + offset.saturating_sub(leaf.start))
                    };
                    let preserved = (
                        preserved(anchor, anchor > cursor),
                        preserved(cursor, cursor > anchor),
                    );
                    let mapped_anchor = preserved
                        .0
                        .is_none()
                        .then(|| this.source_position(anchor, anchor >= cursor));
                    let mapped_cursor = preserved
                        .1
                        .is_none()
                        .then(|| this.source_position(cursor, cursor >= anchor));
                    (
                        anchor,
                        cursor,
                        mapped_anchor,
                        mapped_cursor,
                        owner,
                        preserved,
                    )
                });
                this.install(parsed, cx);
                if let Some((anchor, cursor, mapped_anchor, mapped_cursor, owner, preserved)) =
                    restore
                {
                    this.restore_selection(
                        anchor,
                        cursor,
                        mapped_anchor,
                        mapped_cursor,
                        owner,
                        preserved,
                    );
                }
                this.pending_parse.take();
                if let Some((parent, reason)) = this.reparse.take() {
                    this.parse(reason, parent, cx);
                }
            })
            .ok();
        }));
    }
    fn restore_selection(
        &mut self,
        anchor: usize,
        cursor: usize,
        mapped_anchor: Option<usize>,
        mapped_cursor: Option<usize>,
        owner: Option<usize>,
        preserved: (Option<usize>, Option<usize>),
    ) {
        let reversed = anchor > cursor;
        let collapsed = anchor == cursor;
        let mut anchor = mapped_anchor.map_or(anchor, |source| {
            self.visible_position(source, reversed || collapsed, collapsed)
        });
        let mut cursor = mapped_cursor.map_or(cursor, |source| {
            self.visible_position(source, !reversed || collapsed, collapsed)
        });
        anchor = preserved.0.unwrap_or(anchor);
        cursor = preserved.1.unwrap_or(cursor);
        if collapsed
            && let Some(source) = mapped_anchor
            && source_leaf_at_offset(&self.source_leaves, anchor, false)
                .is_some_and(|leaf| owner.is_some_and(|owner| leaf.source < owner))
        {
            // The old owner may have changed kind or vanished. A source-side
            // lookup toward the next text keeps carets out of earlier blocks.
            anchor = self.visible_position(source, false, false);
            cursor = anchor;
        }
        if (!reversed && anchor > cursor) || (reversed && cursor > anchor) {
            // If the owning leaf survives, keep the caret where its markup was
            // (including trailing markup). A vanished leaf falls toward the next
            // visible block instead of selecting the separator between blocks.
            let end = if reversed { anchor } else { cursor };
            let same_owner = source_leaf_at_offset(&self.source_leaves, end, false)
                .is_some_and(|leaf| owner.is_some_and(|source| leaf.source >= source));
            let caret = if same_owner { end } else { anchor.max(cursor) };
            anchor = caret;
            cursor = caret;
        }
        let same_position = anchor == cursor;
        let anchor_end = !same_position && anchor > cursor;
        let cursor_end = !same_position && cursor > anchor;
        anchor = self.selection_boundary(anchor, anchor_end);
        if same_position {
            cursor = anchor;
        } else {
            cursor = self.selection_boundary(cursor, cursor_end);
        }
        self.selection.move_to(anchor);
        self.selection.select_to(cursor);
    }
    fn selection_boundary(&mut self, offset: usize, end: bool) -> usize {
        let Some(leaf) = source_leaf_at_offset(&self.source_leaves, offset, false) else {
            return 0;
        };
        let local = offset.saturating_sub(leaf.start);
        if local == 0 || local >= leaf.value.len() {
            return offset;
        }
        if leaf.unchanged {
            return offset;
        }
        let text = leaf.value.as_ref();
        let mut cursor = GraphemeCursor::new(local, text.len(), true);
        let boundary = if cursor.is_boundary(text, 0).unwrap_or(false) {
            local
        } else if end {
            cursor
                .next_boundary(text, 0)
                .ok()
                .flatten()
                .unwrap_or(text.len())
        } else {
            cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
        };
        leaf.start + boundary
    }
    fn install(&mut self, parsed: model::background::Document, cx: &mut Context<Self>) {
        let new_document = parsed.generation != self.installed_generation;
        self.installed_generation = parsed.generation;
        self.plain = parsed.plain;
        let old_index = std::mem::replace(&mut self.source_leaves, parsed.source_leaves);
        let old_signatures = std::mem::replace(&mut self.signatures, parsed.signatures);
        if new_document {
            self.selection = Selection::default();
            self.preferred_x = None;
            self.press = None;
            self.autoscroll = None;
            self.pointer = None;
            self.reveal.set(false);
            self.retired.clear();
        } else {
            self.retired.push((old_index, old_signatures));
        }
        let blocks = parsed.blocks;
        let live_keys = parsed.live_keys;
        self.state
            .borrow_mut()
            .retain(|key, _| live_keys.contains(key));
        let old_leaves: HashMap<u64, Rc<Leaf>> = if new_document {
            HashMap::new()
        } else {
            self.leaves
                .iter()
                .map(|leaf| (leaf.key, leaf.clone()))
                .collect()
        };
        self.blocks = blocks
            .into_iter()
            .map(|block| block.bind(&old_leaves))
            .collect();
        self.leaves.clear();
        {
            let mut state = self.state.borrow_mut();
            for block in &self.blocks {
                block.leaves(&mut self.leaves);
                block.ensure_scrolls(&mut state);
            }
        }
        self.text_leaves = self
            .leaves
            .iter()
            .filter(|leaf| !leaf.value.is_empty())
            .cloned()
            .collect();
        debug_assert!(
            self.leaves
                .windows(2)
                .all(|pair| pair[0].source < pair[1].source)
        );
        for leaf in &self.leaves {
            leaf.focus
                .borrow_mut()
                .resize_with(leaf.links.len(), || cx.focus_handle().tab_stop(true));
            if leaf.code
                && self
                    .state
                    .borrow()
                    .get(&leaf.key)
                    .is_none_or(|entry| entry.copy_focus.is_none())
            {
                let focus = cx.focus_handle().tab_stop(true);
                self.state
                    .borrow_mut()
                    .entry(leaf.key)
                    .or_default()
                    .copy_focus = Some(focus);
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.parses_run += 1;
        }
        cx.notify();
    }

    fn source_position(&mut self, offset: usize, end: bool) -> usize {
        let Some(leaf) = source_leaf_at_offset(
            &self.source_leaves,
            offset,
            end && !self.selection.selection().is_empty(),
        ) else {
            return 0;
        };
        let local = offset.saturating_sub(leaf.start);
        if end {
            let at = partition(&leaf.source_map, |(visible, _)| visible.start < local);
            at.checked_sub(1)
                .and_then(|at| leaf.source_map.get(at))
                .map_or(leaf.source, |(_, source)| source.end)
        } else {
            let at = partition(&leaf.source_map, |(visible, _)| visible.end <= local);
            leaf.source_map.get(at).map_or_else(
                || {
                    leaf.source_map
                        .last()
                        .map_or(leaf.source, |(_, source)| source.end)
                },
                |(_, source)| source.start,
            )
        }
    }
    fn visible_position(&mut self, source: usize, end: bool, collapsed: bool) -> usize {
        let at = if end {
            partition(&self.source_leaves, |leaf| {
                if collapsed {
                    leaf.source <= source
                } else {
                    leaf.source < source
                }
            })
            .saturating_sub(1)
        } else {
            partition(&self.source_leaves, |leaf| {
                leaf.source_map
                    .last()
                    .map_or(leaf.source, |(_, range)| range.end)
                    <= source
            })
        };
        let Some(leaf) = self.source_leaves.get(at) else {
            return self
                .source_leaves
                .last()
                .map_or(0, |leaf| leaf.start + leaf.value.len());
        };
        let leaf_index = at;
        if end {
            let at = partition(&leaf.source_map, |(_, range)| range.start < source);
            if at == 0
                && !collapsed
                && let Some(previous) = leaf_index
                    .checked_sub(1)
                    .and_then(|at| self.source_leaves.get(at))
            {
                // An exclusive end on disappearing leading markup excludes
                // the separator before this leaf, even inside a list or row.
                previous.start + previous.value.len()
            } else {
                leaf.start
                    + at.checked_sub(1)
                        .and_then(|at| leaf.source_map.get(at))
                        .map_or(0, |(visible, _)| visible.end)
            }
        } else {
            let at = partition(&leaf.source_map, |(_, range)| range.end <= source);
            leaf.start
                + leaf
                    .source_map
                    .get(at)
                    .map_or(leaf.value.len(), |(visible, _)| visible.start)
        }
    }

    fn changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
    fn copy(&self, via: &'static str, cx: &mut App) {
        let range = self.selection.selection();
        if !range.is_empty()
            && let Some(text) = self.plain.get(range)
        {
            copy_to_clipboard(text, "selection", via, None, cx);
        }
    }
    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection.select(0..self.plain.len());
        self.changed(window, cx);
    }
    fn hit(&self, position: Point<Pixels>) -> Option<Hit> {
        let (leaf, _) = self
            .text_leaves
            .iter()
            .filter_map(|leaf| {
                let bounds = leaf.frame.borrow().as_ref()?.0;
                let dy = (bounds.top() - position.y)
                    .max(Pixels::ZERO)
                    .max(position.y - bounds.bottom());
                let dx = (bounds.left() - position.x)
                    .max(Pixels::ZERO)
                    .max(position.x - bounds.right());
                Some((leaf, f32::from(dy) * 10000. + f32::from(dx)))
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        let (offset, affinity) = leaf.hit(position)?;
        let layout = leaf.frame.borrow().as_ref()?.1.clone();
        Some(Hit {
            leaf: leaf.clone(),
            layout,
            offset: leaf.start + offset,
            affinity,
        })
    }
    fn link_at(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        for (index, leaf) in self.leaves.iter().enumerate() {
            for (link_index, link) in leaf.links.iter().enumerate() {
                if leaf
                    .fragments(link.range.clone(), false, true)
                    .iter()
                    .any(|fragment| fragment.contains(&position))
                {
                    return Some((index, link_index));
                }
            }
        }
        None
    }
    fn open_link(
        &self,
        leaf: usize,
        link: usize,
        via: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(leaf) = self.leaves.get(leaf) else {
            return;
        };
        let links = &leaf.links;
        let Some(link) = links.get(link) else {
            return;
        };
        let url = &link.url;
        let absolute = url.split_once(':').is_some_and(|(scheme, _)| {
            !scheme.is_empty()
                && scheme.bytes().enumerate().all(|(index, byte)| {
                    byte.is_ascii_alphabetic()
                        || index > 0 && (byte.is_ascii_digit() || b"+.-".contains(&byte))
                })
        });
        if self.on_link.is_none() && !absolute {
            let _group = tracing::info_span!("rich-text-link-open", via).entered();
            tracing::info!(reason = "relative link has no handler", "refused");
            return;
        }
        activate(url, via, self.on_link.as_ref(), window, cx);
    }
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hit(event.position) else {
            return;
        };
        self.focus.focus(window, cx);
        let link = (event.click_count == 1 && !event.modifiers.shift)
            .then(|| self.link_at(event.position))
            .flatten();
        self.press = Some(Press {
            start: event.position,
            link,
        });
        self.pointer = Some(event.position);
        if event.modifiers.shift {
            self.selection.select_to(hit.offset);
        } else {
            self.selection.begin(
                hit.offset,
                event.click_count,
                || hit.word_range(),
                || hit.block_range(),
            );
        }
        self.selection
            .set_upstream(hit.affinity == Affinity::Upstream);
        self.preferred_x = None;
        self.changed(window, cx);
    }
    fn drag_to(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Press { start, link }) = &mut self.press {
            if link.is_some() && !moved_past(*start, position, Space::S4.px(window, cx)) {
                return;
            }
            *link = None;
        } else {
            return;
        }
        if self.press.is_some() {
            let scrolls: Vec<_> = self
                .state
                .borrow()
                .values()
                .filter_map(|entry| entry.scroll.clone())
                .collect();
            for scroll in scrolls {
                let bounds = scroll.bounds();
                if position.y >= bounds.top()
                    && position.y <= bounds.bottom()
                    && scroll.max_offset().x > Pixels::ZERO
                {
                    let delta = if position.x > bounds.right() {
                        bounds.right() - position.x
                    } else if position.x < bounds.left() {
                        bounds.left() - position.x
                    } else {
                        Pixels::ZERO
                    };
                    if delta != Pixels::ZERO {
                        let mut offset = scroll.offset();
                        offset.x = (offset.x + delta).clamp(-scroll.max_offset().x, Pixels::ZERO);
                        scroll.set_offset(offset);
                    }
                }
            }
        }
        if let Some(hit) = self.hit(position) {
            self.selection
                .extend(hit.offset, || hit.word_range(), || hit.block_range());
            self.changed(window, cx);
        }
    }
    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) || self.press.is_none() {
            return;
        }
        self.pointer = Some(event.position);
        self.drag_to(event.position, window, cx);
        if self.autoscroll.is_none() {
            self.autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(30))
                        .await;
                    let active = this.update_in(cx, |this, window, cx| {
                        if this.press.is_none() {
                            return false;
                        }
                        if let Some(position) = this.pointer {
                            this.drag_to(position, window, cx);
                        }
                        true
                    });
                    if active.ok() != Some(true) {
                        break;
                    }
                }
            }));
        }
    }
    fn extend(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.selection.cursor();
        let affinity = if self.selection.upstream() {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        let mut result = None;
        if !motion.is_vertical() {
            self.preferred_x = None;
        }
        if motion.needs_layout() {
            if let Some(leaf) = leaf_at_offset(&self.text_leaves, cursor, false) {
                let mut index = self
                    .text_leaves
                    .partition_point(|entry| entry.source < leaf.source);
                // Down starts at the preceding row's end. Entering the next
                // leaf is the move itself, so don't advance to it twice.
                let past_end = cursor.saturating_sub(leaf.start + leaf.value.len());
                if past_end > 0
                    && !matches!(motion, Motion::Down)
                    && let Some(next) = self.text_leaves.get(index + 1)
                    && (matches!(motion, Motion::RowEnd) || next.start - cursor < past_end)
                {
                    index += 1;
                }
                let leaf = &self.text_leaves[index];
                let frame = leaf.frame.borrow();
                if let Some((_, layout)) = frame.as_ref() {
                    let local = cursor
                        .saturating_sub(leaf.start)
                        .min(leaf.content.plain_text().len());
                    result = motion
                        .target(
                            &Boundaries::new(leaf.content.plain_text()),
                            Some(layout),
                            (local, affinity),
                            &mut self.preferred_x,
                            1,
                        )
                        .map(|(offset, affinity)| (leaf.start + offset, affinity));
                    let row = layout.row_of(local, affinity);
                    let adjacent = match motion {
                        Motion::Up if row == 0 => index.checked_sub(1),
                        Motion::Down
                            if row + 1 == layout.row_count()
                                && index + 1 < self.text_leaves.len() =>
                        {
                            Some(index + 1)
                        }
                        _ => None,
                    };
                    if let Some(next) = adjacent {
                        let leaf = &self.text_leaves[next];
                        let frame = leaf.frame.borrow();
                        if let Some((_, layout)) = frame.as_ref() {
                            let row = if next < index {
                                layout.row_count() - 1
                            } else {
                                0
                            };
                            let mut offset =
                                layout.offset_in_row(row, self.preferred_x.unwrap_or_default());
                            if past_end > 0 && next > index {
                                // A narrow preceding row can map to column zero.
                                let text = Boundaries::new(leaf.content.plain_text());
                                offset = offset.max(text.next_grapheme(0));
                            }
                            result = Some((leaf.start + offset, Affinity::Downstream));
                        }
                    }
                }
            }
        } else {
            result = motion.target(
                &Boundaries::new(&self.plain),
                None,
                (cursor, affinity),
                &mut self.preferred_x,
                1,
            );
        }
        if let Some((offset, affinity)) = result {
            if let Some(anchor) = motion.selection_anchor(self.selection.selection()) {
                self.selection.move_to(anchor);
            }
            self.selection
                .select_to(Boundaries::new(&self.plain).grapheme_boundary(offset));
            self.reveal.set(true);
            self.selection.set_upstream(affinity == Affinity::Upstream);
            self.changed(window, cx);
        }
    }

    fn menu(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Menu, Option<Bounds<Pixels>>)> {
        if position.is_some() {
            self.focus.focus(window, cx);
        }
        let origin = window
            .focused(cx)
            .filter(|_| self.focus.contains_focused(window, cx))
            .unwrap_or_else(|| self.focus.clone());
        if let Some(position) = position {
            let selected = self.selection.selection();
            let inside = self.leaves.iter().any(|leaf| {
                let start = selected
                    .start
                    .saturating_sub(leaf.start)
                    .min(leaf.content.plain_text().len());
                let end = selected
                    .end
                    .saturating_sub(leaf.start)
                    .min(leaf.content.plain_text().len());
                start < end
                    && leaf
                        .fragments(start..end, true, false)
                        .iter()
                        .any(|rect| rect.contains(&position))
            });
            if !inside && let Some(hit) = self.hit(position) {
                self.selection.move_to(hit.offset);
                self.changed(window, cx);
            }
        }
        let link = position
            .and_then(|position| self.link_at(position))
            .or_else(|| {
                position
                    .is_none()
                    .then(|| {
                        self.leaves.iter().enumerate().find_map(|(leaf, text)| {
                            text.focus
                                .borrow()
                                .iter()
                                .position(|focus| focus.is_focused(window))
                                .map(|index| (leaf, index))
                        })
                    })
                    .flatten()
            });
        let code = position
            .and_then(|position| {
                let state = self.state.borrow();
                self.leaves.iter().position(|leaf| {
                    leaf.code
                        && state
                            .get(&leaf.key)
                            .and_then(|entry| entry.bounds)
                            .is_some_and(|bounds| bounds.contains(&position))
                })
            })
            .or_else(|| {
                position.is_none().then(|| {
                    self.leaves.iter().position(|leaf| {
                        let focus = leaf
                            .code
                            .then(|| {
                                self.state
                                    .borrow()
                                    .get(&leaf.key)
                                    .and_then(|entry| entry.copy_focus.clone())
                            })
                            .flatten();
                        focus.is_some_and(|focus| focus.is_focused(window))
                    })
                })?
            });
        let focus = self.focus.clone();
        let mut menu = crate::rich_text::selectable::selection_context_menu(
            "markdown-context-menu",
            focus.clone(),
            self.selection.selection().is_empty(),
            self.plain.is_empty(),
            link.map(|(leaf, link)| self.leaves[leaf].links[link].url.clone()),
            None,
            cx,
        );
        if let Some(index) = code {
            let code = SharedString::new(self.leaves[index].content.plain_text());
            let empty = code.is_empty();
            menu = menu
                .entry(yard_i18n::t(cx, "yard_ui.copy_code_menu"), move |_, cx| {
                    copy_to_clipboard(&code, "code", "menu", None, cx)
                })
                .disabled(empty);
        }
        for extend in &self.extensions {
            menu = extend(menu, window, cx);
        }
        menu.text_origin = Some(origin);
        let anchor = link
            .and_then(|(index, link)| {
                self.leaves[index]
                    .fragments(self.leaves[index].links[link].range.clone(), false, false)
                    .first()
                    .copied()
            })
            .or_else(|| {
                code.and_then(|index| {
                    self.state
                        .borrow()
                        .get(&self.leaves[index].key)
                        .and_then(|entry| entry.bounds)
                })
            })
            .or_else(|| {
                let offset = self.selection.cursor();
                leaf_at_offset(&self.text_leaves, offset, false).and_then(|leaf| {
                    let frame = leaf.frame.borrow();
                    let (bounds, layout) = frame.as_ref()?;
                    (offset >= leaf.start && offset <= leaf.start + leaf.value.len()).then(|| {
                        let local = offset - leaf.start;
                        let row = layout.row_of(local, Affinity::Downstream);
                        let mut origin = layout.row_origin(bounds.origin, row);
                        origin.x += layout.x_in_row(row, local);
                        Bounds::new(origin, size(Pixels::ZERO, layout.line_height()))
                    })
                })
            });
        Some((menu, anchor))
    }

    fn selection_position(&self, offset: usize) -> Option<TextPosition> {
        let leaf = leaf_at_offset(
            &self.text_leaves,
            offset,
            !self.selection.selection().is_empty()
                && offset == self.selection.anchor().max(self.selection.cursor()),
        )?;
        let local = offset
            .saturating_sub(leaf.start)
            .min(leaf.content.plain_text().len());
        let mut runs = leaf.runs.borrow_mut();
        runs.set_selection(local, local, Affinity::Downstream);
        let root = self.state.borrow().get(&leaf.key)?.id?;
        runs.nodes(|key| crate::a11y_producer::synthetic(root, key))?
            .1
            .map(|selection| selection.focus)
    }
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_a11y_selection_by_id(
        &mut self,
        selection: TextSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_a11y_selection_by_id(selection, window, cx)
    }

    fn apply_a11y_selection_by_id(
        &mut self,
        selection: TextSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let resolve = |position: TextPosition| {
            self.text_leaves.iter().find_map(|leaf| {
                let mut runs = leaf.runs.borrow_mut();
                let run = runs.published_run(position.node).ok()?;
                runs.resolve((run, position.character_index))
                    .map(|(offset, _)| leaf.start + offset)
            })
        };
        let (Some(anchor), Some(focus)) = (resolve(selection.anchor), resolve(selection.focus))
        else {
            return false;
        };
        self.selection.move_to(anchor);
        self.selection.select_to(focus);
        self.changed(window, cx);
        true
    }
}

fn copy_code_label(cx: &App) -> SharedString {
    yard_i18n::t(cx, "yard_ui.copy_code")
}

impl Focusable for Markdown {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Resolve every plain-text position against the non-empty text index. An
/// exclusive end exactly on a leaf start stays with the preceding text.
fn source_leaf_at_offset(
    leaves: &[model::background::SourceLeaf],
    offset: usize,
    exclusive_end: bool,
) -> Option<&model::background::SourceLeaf> {
    let at = leaves.partition_point(|leaf| {
        if exclusive_end {
            leaf.start < offset
        } else {
            leaf.start <= offset
        }
    });
    leaves.get(at.saturating_sub(1))
}
fn leaf_at_offset(leaves: &[Rc<Leaf>], offset: usize, exclusive_end: bool) -> Option<&Rc<Leaf>> {
    let at = partition(leaves, |leaf| {
        if exclusive_end {
            leaf.start < offset
        } else {
            leaf.start <= offset
        }
    });
    leaves.get(at.saturating_sub(1))
}

fn partition<T>(entries: &[T], predicate: impl FnMut(&T) -> bool) -> usize {
    entries.partition_point(predicate)
}
