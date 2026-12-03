//! A multi-line text input. It wraps at the viewport's width, scrolls
//! vertically, and shares `TextInput`'s editing core: the value, the
//! selection, IME composition, and undo.

mod element;
mod layout;
mod runs;

use crate::text_input::editing::{Edit, Editing, HistoryLimit};
use element::{Frame, TextAreaElement};
use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, Context, Div, ElementId, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollEvent, SharedString, Stateful, Subscription, Task,
    UTF16Selection, Window, accesskit::ActionData, div, fill, point, prelude::*, px, size,
};
pub use layout::Affinity;
use layout::{Layout, LayoutKey};
pub use runs::RunInfo;
use runs::{A11yRuns, Endpoint};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::Duration,
};
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Space, TextInputEvent,
    text::{CARET_WIDTH, editor_text},
};

const KEY_CONTEXT: &str = "TextArea";
const BLINK: Duration = Duration::from_millis(500);
const DEFAULT_ROWS: usize = 3;
/// At most 100 undo entries, holding at most 4 MiB of text together.
const HISTORY: HistoryLimit = HistoryLimit {
    entries: 100,
    bytes: 4 * 1024 * 1024,
};

pub(crate) mod actions {
    use gpui::actions;
    actions!(
        text_area,
        [
            Newline,
            Confirm,
            Left,
            Right,
            SelectLeft,
            SelectRight,
            WordLeft,
            WordRight,
            SelectWordLeft,
            SelectWordRight,
            Up,
            Down,
            SelectUp,
            SelectDown,
            PageUp,
            PageDown,
            SelectPageUp,
            SelectPageDown,
            RowStart,
            RowEnd,
            SelectRowStart,
            SelectRowEnd,
            TextStart,
            TextEnd,
            SelectTextStart,
            SelectTextEnd,
            ScrollToStart,
            ScrollToEnd,
            Backspace,
            Delete,
            DeleteWordBackward,
            SelectAll,
            Copy,
            Cut,
            Paste,
            Undo,
            Redo,
        ]
    );
}
use actions::*;

// TODO(text-area): call `bind_text_area_keys` from `yard_app/startup` beside
// `bind_text_input_keys`. Production cannot call dev code; promotion unblocks it.
/// Registers the platform's multi-line editing keys in the `TextArea` context.
pub fn bind_text_area_keys(cx: &mut App) {
    let mut bindings: Vec<(&str, Box<dyn gpui::Action>)> = vec![
        ("enter", Box::new(Newline)),
        ("shift-enter", Box::new(Newline)),
        ("left", Box::new(Left)),
        ("right", Box::new(Right)),
        ("shift-left", Box::new(SelectLeft)),
        ("shift-right", Box::new(SelectRight)),
        ("up", Box::new(Up)),
        ("down", Box::new(Down)),
        ("shift-up", Box::new(SelectUp)),
        ("shift-down", Box::new(SelectDown)),
        ("pageup", Box::new(PageUp)),
        ("pagedown", Box::new(PageDown)),
        ("shift-pageup", Box::new(SelectPageUp)),
        ("shift-pagedown", Box::new(SelectPageDown)),
        ("backspace", Box::new(Backspace)),
        ("delete", Box::new(Delete)),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend::<[(&str, Box<dyn gpui::Action>); _]>([
        ("cmd-enter", Box::new(Confirm)),
        ("alt-left", Box::new(WordLeft)),
        ("alt-right", Box::new(WordRight)),
        ("alt-shift-left", Box::new(SelectWordLeft)),
        ("alt-shift-right", Box::new(SelectWordRight)),
        ("cmd-left", Box::new(RowStart)),
        ("cmd-right", Box::new(RowEnd)),
        ("ctrl-a", Box::new(RowStart)),
        ("ctrl-e", Box::new(RowEnd)),
        ("cmd-shift-left", Box::new(SelectRowStart)),
        ("cmd-shift-right", Box::new(SelectRowEnd)),
        ("ctrl-shift-a", Box::new(SelectRowStart)),
        ("ctrl-shift-e", Box::new(SelectRowEnd)),
        ("cmd-up", Box::new(TextStart)),
        ("cmd-down", Box::new(TextEnd)),
        ("cmd-shift-up", Box::new(SelectTextStart)),
        ("cmd-shift-down", Box::new(SelectTextEnd)),
        ("home", Box::new(ScrollToStart)),
        ("end", Box::new(ScrollToEnd)),
        ("alt-backspace", Box::new(DeleteWordBackward)),
        ("cmd-a", Box::new(SelectAll)),
        ("cmd-c", Box::new(Copy)),
        ("cmd-x", Box::new(Cut)),
        ("cmd-v", Box::new(Paste)),
        ("cmd-z", Box::new(Undo)),
        ("cmd-shift-z", Box::new(Redo)),
    ]);
    #[cfg(not(target_os = "macos"))]
    bindings.extend::<[(&str, Box<dyn gpui::Action>); _]>([
        ("ctrl-enter", Box::new(Confirm)),
        ("ctrl-left", Box::new(WordLeft)),
        ("ctrl-right", Box::new(WordRight)),
        ("ctrl-shift-left", Box::new(SelectWordLeft)),
        ("ctrl-shift-right", Box::new(SelectWordRight)),
        ("home", Box::new(RowStart)),
        ("end", Box::new(RowEnd)),
        ("shift-home", Box::new(SelectRowStart)),
        ("shift-end", Box::new(SelectRowEnd)),
        ("ctrl-home", Box::new(TextStart)),
        ("ctrl-end", Box::new(TextEnd)),
        ("ctrl-shift-home", Box::new(SelectTextStart)),
        ("ctrl-shift-end", Box::new(SelectTextEnd)),
        ("ctrl-backspace", Box::new(DeleteWordBackward)),
        ("ctrl-a", Box::new(SelectAll)),
        ("ctrl-c", Box::new(Copy)),
        ("ctrl-x", Box::new(Cut)),
        ("ctrl-v", Box::new(Paste)),
        ("ctrl-z", Box::new(Undo)),
        ("ctrl-y", Box::new(Redo)),
        ("ctrl-shift-z", Box::new(Redo)),
    ]);
    let _group = tracing::info_span!("text-area-keys", count = bindings.len()).entered();
    let specs = bindings
        .into_iter()
        .map(|(keys, action)| {
            yard_keymap::BindingSpec::new(
                keys,
                action,
                Some(KEY_CONTEXT),
                yard_keymap::BindingSource::Ui,
            )
        })
        .collect();
    let bound = yard_keymap::register_bindings(cx, specs);
    tracing::debug!(
        count = bound.iter().filter(|bound| **bound).count(),
        "text area keys bound"
    );
}

/// One rule for every way text enters: `CRLF`, `CR`, `NEL`, `LS`, and `PS`
/// become `LF`, and a tab becomes four spaces.
fn normalize(text: &str) -> String {
    normalize_mapped(text, None).0
}

/// [`normalize`], also mapping a UTF-16 range of `text` to a byte range of
/// the result. A position inside a `CRLF` pair lands after its `LF`.
fn normalize_mapped(text: &str, range_utf16: Option<Range<usize>>) -> (String, Range<usize>) {
    let mut normalized = String::with_capacity(text.len());
    let mut utf16 = 0;
    let (mut start, mut end) = (None, None);
    let mut chars = text.chars().peekable();
    loop {
        if let Some(range) = &range_utf16 {
            if start.is_none() && utf16 >= range.start {
                start = Some(normalized.len());
            }
            if end.is_none() && utf16 >= range.end {
                end = Some(normalized.len());
            }
        }
        let Some(c) = chars.next() else {
            break;
        };
        utf16 += c.len_utf16();
        match c {
            '\r' => {
                if chars.next_if_eq(&'\n').is_some() {
                    utf16 += 1;
                }
                normalized.push('\n');
            }
            '\u{85}' | '\u{2028}' | '\u{2029}' => normalized.push('\n'),
            '\t' => normalized.push_str("    "),
            c => normalized.push(c),
        }
    }
    let len = normalized.len();
    let start = start.unwrap_or(len);
    (normalized, start..end.unwrap_or(len).max(start))
}

#[derive(Clone, Copy)]
enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    TextStart,
    TextEnd,
}

impl Motion {
    fn is_vertical(self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::PageUp | Self::PageDown)
    }
}

/// The text style and geometry of the last frame.
struct Metrics {
    font: Font,
    font_size: Pixels,
    line_height: Pixels,
    color: Hsla,
    /// The wrap width.
    width: Pixels,
    /// The part of the viewport that is on screen, in window coordinates.
    viewport: Bounds<Pixels>,
    /// Where the first row starts before scrolling.
    text_origin: Point<Pixels>,
    /// The on-screen viewport without its padding: where rows are shown.
    /// Scroll limits, page movement, and reveal use it.
    inner: Bounds<Pixels>,
}

/// One diagnostic per text area until its text changes; every occurrence is
/// in the lifecycle trace. A backend's error is never formatted: it could
/// carry the text.
#[derive(Default)]
struct Failure(Cell<bool>);

impl Failure {
    fn report(&self, operation: &'static str) {
        tracing::trace!(operation, "text area rendering failed");
        if !self.0.replace(true) {
            log::error!("could not {operation} text area");
        }
    }
}

/// UTF-16 offsets at checkpoints of one revision of the text: every line
/// start and every kilobyte within a long line. A conversion scans from the
/// nearest checkpoint only.
struct Utf16Index {
    revision: u64,
    /// `(byte offset, UTF-16 offset)`, in order.
    checkpoints: Vec<(usize, usize)>,
}

const CHECKPOINT_BYTES: usize = 1024;

/// How often the selection grows while the pointer is held outside the
/// viewport during a drag.
const AUTOSCROLL: Duration = Duration::from_millis(30);

/// A multi-line text input with wrapping, vertical scrolling, selection,
/// clipboard, undo, and IME composition.
pub struct TextArea {
    focus: FocusHandle,
    pub(crate) menu: crate::text_input::context_menu::Options,
    editing: Editing,
    label: Option<SharedString>,
    placeholder: SharedString,
    rows: usize,
    read_only: bool,
    disabled: bool,
    /// The x that vertical movement keeps across short rows.
    preferred_x: Option<Pixels>,
    scroll_y: Pixels,
    /// The caret's row is shown at the next layout.
    reveal: bool,
    /// Counts text changes, for the caches.
    revision: u64,
    metrics: Option<Metrics>,
    layout: Option<Rc<Layout>>,
    utf16: RefCell<Option<Utf16Index>>,
    utf16_scanned: Cell<usize>,
    /// The value for assistive technology, per revision.
    a11y_value: Option<(u64, SharedString)>,
    /// The text runs and selection for assistive technology, shared with the
    /// accessibility tree's callback.
    a11y: Rc<RefCell<A11yRuns>>,
    fragments_computed: usize,
    selecting: bool,
    /// Where the pointer is during a drag, and the task that keeps scrolling
    /// while it is outside the viewport.
    drag_position: Option<Point<Pixels>>,
    autoscroll: Option<Task<()>>,
    focused: bool,
    blink_on: bool,
    active: bool,
    failed: Failure,
    _blink: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TextInputEvent> for TextArea {}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextArea {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let subscriptions = vec![
            cx.on_focus(&focus, window, |this, _, cx| {
                this.focused = true;
                this.show_cursor(cx);
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.focused = false;
                this.stop_drag();
                cx.notify();
            }),
        ];
        let blink = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let alive = this.update(cx, |this, cx| {
                    if !this.focused {
                        return;
                    }
                    if crate::reduced_motion(cx) {
                        this.blink_on = true;
                        this.active = false;
                        return;
                    }
                    this.blink_on = this.active || !this.blink_on;
                    this.active = false;
                    tracing::trace!(on = this.blink_on, "text area caret blink");
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            focus,
            menu: Default::default(),
            editing: Editing::with_history_limit(HISTORY),
            label: None,
            placeholder: SharedString::default(),
            rows: DEFAULT_ROWS,
            read_only: false,
            disabled: false,
            preferred_x: None,
            scroll_y: Pixels::ZERO,
            reveal: false,
            revision: 0,
            metrics: None,
            layout: None,
            utf16: RefCell::new(None),
            utf16_scanned: Cell::new(0),
            a11y_value: None,
            a11y: Rc::default(),
            fragments_computed: 0,
            selecting: false,
            drag_position: None,
            autoscroll: None,
            focused: false,
            blink_on: true,
            active: false,
            failed: Failure::default(),
            _blink: blink,
            _subscriptions: subscriptions,
        }
    }

    /// Sets the name announced by assistive technology.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Updates the name announced by assistive technology.
    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.label = Some(label.into());
        cx.notify();
    }

    /// The text shown, muted, while the value is empty.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Updates the placeholder without changing the value.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = text.into();
        cx.notify();
    }

    /// The viewport's height in lines. The default is 3.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows.max(1);
        self
    }

    /// Refuses user input and removes this editor from tab traversal.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.focus = self.focus.tab_stop(!disabled);
        self
    }

    /// Whether the user may only read, select, and copy the value.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Turns read-only on or off. Turning it on ends a composition, keeping
    /// its text.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if read_only && self.editing.marked().is_some() {
            self.editing.unmark();
            self.revision += 1;
        }
        self.read_only = read_only;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        self.editing.text()
    }

    /// Replaces the value, forgets the undo history, puts the caret at the
    /// end, and scrolls to the top.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("text-area-set").entered();
        let text = normalize(&text.into());
        let changed = self.text() != text;
        tracing::debug!(text_len = text.len(), changed, "set");
        self.editing.set_text(text);
        self.revision += 1;
        self.preferred_x = None;
        // A loaded value is shown from its first row. The caret, at the end,
        // is revealed by the next edit or movement.
        self.scroll_y = Pixels::ZERO;
        self.reveal = false;
        if changed {
            self.changed(cx);
        } else {
            self.show_cursor(cx);
        }
    }

    /// The caret's byte offset and its row affinity.
    #[doc(hidden)]
    pub fn caret(&self) -> (usize, Affinity) {
        (self.editing.cursor(), self.affinity())
    }

    #[doc(hidden)]
    pub fn selection(&self) -> Range<usize> {
        self.editing.selection()
    }

    #[doc(hidden)]
    pub fn selection_reversed(&self) -> bool {
        self.editing.reversed()
    }

    #[doc(hidden)]
    pub fn scroll_y(&self) -> Pixels {
        self.scroll_y
    }

    /// The byte extents of the visual rows from the last layout.
    #[doc(hidden)]
    pub fn visual_rows(&self) -> Vec<Range<usize>> {
        self.layout
            .as_ref()
            .map(|layout| layout.rows().collect())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn undo_len(&self) -> usize {
        self.editing.undo_len()
    }

    /// The text kept by undo and redo together, in bytes, without the value.
    #[doc(hidden)]
    pub fn history_bytes(&self) -> usize {
        self.editing.history_bytes()
    }

    /// The selection fragments the last frame computed, before clipping.
    #[doc(hidden)]
    pub fn selection_fragments_computed_in_last_paint(&self) -> usize {
        self.fragments_computed
    }

    /// The wrap boundaries examined while building the rows of the last
    /// layout.
    #[doc(hidden)]
    pub fn wrap_boundaries_visited_in_last_layout(&self) -> usize {
        self.layout.as_ref().map_or(0, |layout| layout.wrap_visits)
    }

    /// The bytes examined by grapheme boundary work for points, in total.
    #[doc(hidden)]
    pub fn grapheme_bytes_scanned(&self) -> usize {
        self.editing.grapheme_bytes_scanned()
    }

    /// The bytes examined by UTF-16 conversions and their index, in total.
    #[doc(hidden)]
    pub fn utf16_bytes_scanned(&self) -> usize {
        self.utf16_scanned.get()
    }

    /// Hands the frame's layout, value, and selection to the accessibility
    /// state. The runs are built from them only when asked for.
    fn sync_a11y(&mut self, layout: Rc<Layout>) {
        let value = self.a11y_value();
        let selection = self.editing.selection();
        let cursor = self.editing.cursor();
        let anchor = if self.editing.reversed() {
            selection.end
        } else {
            selection.start
        };
        let mut a11y = self.a11y.borrow_mut();
        a11y.set_source(layout, value, self.revision);
        a11y.set_selection(anchor, cursor, self.affinity());
    }

    /// Brings the accessibility state up to date with the current value.
    fn current_a11y(&mut self, window: &Window) -> bool {
        match self.layout(window) {
            Some(layout) => {
                self.sync_a11y(layout);
                true
            }
            None => false,
        }
    }

    /// The text runs the accessibility tree is made from.
    #[doc(hidden)]
    pub fn a11y_runs(&mut self, window: &Window) -> Vec<RunInfo> {
        if !self.current_a11y(window) {
            return Vec::new();
        }
        self.a11y
            .borrow_mut()
            .runs()
            .map(|runs| (*runs).clone())
            .unwrap_or_default()
    }

    /// The selection's anchor and focus as (run, grapheme slot).
    #[doc(hidden)]
    pub fn a11y_selection(&mut self, window: &Window) -> (Endpoint, Endpoint) {
        self.current_a11y(window);
        self.a11y
            .borrow_mut()
            .selection()
            .unwrap_or(((0, 0), (0, 0)))
    }

    /// The bytes examined while segmenting the text into runs, in total.
    #[doc(hidden)]
    pub fn a11y_grapheme_bytes_scanned(&self) -> usize {
        self.a11y.borrow().scanned()
    }

    /// A complete accessibility tree of the text area: its node, its runs in
    /// logical order, and the selection. Built like the window's tree, and
    /// recorded as published.
    #[doc(hidden)]
    pub fn a11y_tree_update(&mut self, window: &Window) -> gpui::accesskit::TreeUpdate {
        use gpui::accesskit::{Node, NodeId, Role, Tree, TreeId, TreeUpdate};
        let root = NodeId(1);
        self.current_a11y(window);
        let mut parent = Node::new(Role::MultilineTextInput);
        parent.set_value(self.a11y_value().to_string());
        parent.set_label(self.accessible_name().to_string());
        if self.read_only {
            parent.set_read_only();
        }
        if self.disabled {
            parent.set_disabled();
        }
        let mut nodes = Vec::new();
        let published = self.a11y.borrow_mut().nodes(|key| {
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&root.0, &mut hasher);
            std::hash::Hash::hash(&key, &mut hasher);
            NodeId(std::hash::Hasher::finish(&hasher))
        });
        if let Some((runs, selection)) = published {
            parent.set_children(runs.iter().map(|(id, _)| *id).collect::<Vec<_>>());
            if let Some(selection) = selection {
                parent.set_text_selection(selection);
            }
            nodes = runs;
        }
        nodes.insert(0, (root, parent));
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(root)),
            tree_id: TreeId::ROOT,
            focus: root,
        }
    }

    /// Selects as an AccessKit `SetTextSelection` asks, by text run node.
    /// The nodes must be from the last published tree, built from the
    /// current text and layout; otherwise the request is refused at `INFO`
    /// and nothing changes.
    #[doc(hidden)]
    pub fn set_a11y_selection_by_id(
        &mut self,
        selection: gpui::accesskit::TextSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.disabled {
            return false;
        }
        self.current_a11y(window);
        let resolved = {
            let mut a11y = self.a11y.borrow_mut();
            a11y.published_run(selection.anchor.node)
                .and_then(|anchor| Ok((anchor, a11y.published_run(selection.focus.node)?)))
        };
        match resolved {
            Ok((anchor, focus)) => self.set_a11y_selection(
                (anchor, selection.anchor.character_index),
                (focus, selection.focus.character_index),
                window,
                cx,
            ),
            Err(reason) => {
                let _group = tracing::info_span!("text-area-a11y-selection").entered();
                tracing::info!(reason, "text area selection refused");
                false
            }
        }
    }

    /// How many times the runs were built.
    #[doc(hidden)]
    pub fn a11y_runs_built(&self) -> usize {
        self.a11y.borrow().builds()
    }

    /// Selects from `anchor` to `focus`, given as (run, grapheme slot), as
    /// assistive technology asks. Also works when read-only. An endpoint that
    /// does not exist is refused at `INFO` and changes nothing.
    #[doc(hidden)]
    pub fn set_a11y_selection(
        &mut self,
        anchor: Endpoint,
        focus: Endpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let _group = tracing::info_span!("text-area-a11y-selection").entered();
        if self.disabled {
            return false;
        }
        self.current_a11y(window);
        let resolved = {
            let mut a11y = self.a11y.borrow_mut();
            a11y.resolve(anchor).zip(a11y.resolve(focus))
        };
        let Some(((anchor, _), (focus, affinity))) = resolved else {
            tracing::info!(
                anchor_run = anchor.0,
                anchor_slot = anchor.1,
                focus_run = focus.0,
                focus_slot = focus.1,
                "text area selection refused: no such run position"
            );
            return false;
        };
        self.preferred_x = None;
        self.editing.move_to(anchor);
        self.editing.select_to(focus);
        self.set_affinity(affinity);
        self.reveal = true;
        tracing::debug!(
            selection_len = self.editing.selection().len(),
            "selection set"
        );
        window.notify_text_selection_changed(&self.focus);
        self.show_cursor(cx);
        true
    }

    fn affinity(&self) -> Affinity {
        if self.editing.upstream() {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        }
    }

    fn set_affinity(&mut self, affinity: Affinity) {
        self.editing.set_upstream(affinity == Affinity::Upstream);
    }

    fn accessible_name(&self) -> SharedString {
        self.label
            .clone()
            .unwrap_or_else(|| self.placeholder.clone())
    }

    /// The value for assistive technology, built once per revision.
    fn a11y_value(&mut self) -> SharedString {
        match &self.a11y_value {
            Some((revision, value)) if *revision == self.revision => value.clone(),
            _ => {
                let value = SharedString::from(self.text().to_owned());
                self.a11y_value = Some((self.revision, value.clone()));
                value
            }
        }
    }

    fn show_cursor(&mut self, cx: &mut Context<Self>) {
        self.blink_on = true;
        self.active = true;
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.show_cursor(cx);
        self.failed.0.set(false);
        tracing::trace!(text_len = self.text().len(), "text changed");
        cx.emit(TextInputEvent::Changed);
    }

    /// After the value or the composition changed.
    fn edited(&mut self, changed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        self.preferred_x = None;
        self.reveal = true;
        window.notify_text_input_changed(&self.focus);
        if changed {
            self.changed(cx);
        } else {
            self.show_cursor(cx);
        }
    }

    /// An edit from the keyboard, the clipboard, the IME, or assistive
    /// technology. The trace has lengths, never the text.
    fn edit(
        &mut self,
        kind: &'static str,
        range: Option<Range<usize>>,
        text: &str,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _group = tracing::info_span!("text-area-edit", kind).entered();
        let before = self.text().len();
        let changed = self.editing.replace(range, text, edit);
        let after = self.text().len();
        tracing::debug!(
            inserted_len = text.len(),
            removed_len = before + text.len() - after,
            text_len = after,
            changed,
            "edited"
        );
        if !text.is_empty() {
            // The caret follows what was inserted: at a soft break it stays on
            // the row of the new text. A deletion keeps the caret's row.
            self.set_affinity(Affinity::Upstream);
        }
        self.edited(changed, window, cx);
    }

    fn editable(&self) -> bool {
        !self.disabled && !self.read_only && self.editing.marked().is_none()
    }

    /// The UTF-16 index of the current revision, built on first use.
    fn with_utf16_index<R>(&self, f: impl FnOnce(&Utf16Index) -> R) -> R {
        let mut index = self.utf16.borrow_mut();
        if index
            .as_ref()
            .is_none_or(|index| index.revision != self.revision)
        {
            let text = self.text();
            let mut checkpoints = vec![(0, 0)];
            let mut utf16 = 0;
            let mut last = 0;
            for (offset, c) in text.char_indices() {
                if offset - last >= CHECKPOINT_BYTES {
                    checkpoints.push((offset, utf16));
                    last = offset;
                }
                utf16 += c.len_utf16();
                if c == '\n' {
                    checkpoints.push((offset + 1, utf16));
                    last = offset + 1;
                }
            }
            self.utf16_scanned
                .set(self.utf16_scanned.get() + text.len());
            *index = Some(Utf16Index {
                revision: self.revision,
                checkpoints,
            });
        }
        f(index.as_ref().expect("built above"))
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let offset = offset.min(self.text().len());
        let (start, utf16) = self.with_utf16_index(|index| {
            let checkpoint = index
                .checkpoints
                .partition_point(|(bytes, _)| *bytes <= offset)
                .saturating_sub(1);
            index.checkpoints[checkpoint]
        });
        let scanned = &self.text()[start..offset];
        self.utf16_scanned
            .set(self.utf16_scanned.get() + scanned.len());
        utf16 + scanned.chars().map(char::len_utf16).sum::<usize>()
    }

    fn offset_from_utf16(&self, target: usize) -> usize {
        let (start, mut utf16) = self.with_utf16_index(|index| {
            let checkpoint = index
                .checkpoints
                .partition_point(|(_, utf16)| *utf16 <= target)
                .saturating_sub(1);
            index.checkpoints[checkpoint]
        });
        let text = self.text();
        let mut offset = text.len();
        for (index, c) in text[start..].char_indices() {
            if utf16 >= target {
                offset = start + index;
                break;
            }
            utf16 += c.len_utf16();
        }
        self.utf16_scanned
            .set(self.utf16_scanned.get() + offset - start);
        offset
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    /// The layout for the current text, shaped again only when the text, the
    /// width, or the style changed.
    fn layout(&mut self, window: &Window) -> Option<Rc<Layout>> {
        let metrics = self.metrics.as_ref()?;
        let key = LayoutKey {
            revision: self.revision,
            width: metrics.width,
            font: metrics.font.clone(),
            font_size: metrics.font_size,
            line_height: metrics.line_height,
            color: metrics.color,
            marked: self.editing.marked(),
        };
        if let Some(layout) = &self.layout
            && layout.key == key
        {
            return Some(layout.clone());
        }
        tracing::trace!(
            text_len = self.text().len(),
            width = f32::from(key.width),
            "text area layout"
        );
        match Layout::shape(self.editing.text(), key, window) {
            Ok(layout) => {
                let layout = Rc::new(layout);
                self.layout = Some(layout.clone());
                Some(layout)
            }
            Err(_) => {
                self.failed.report("shape");
                None
            }
        }
    }

    fn inner(&self) -> Bounds<Pixels> {
        self.metrics
            .as_ref()
            .map_or_else(Bounds::default, |metrics| metrics.inner)
    }

    fn max_scroll(&self, layout: &Layout) -> Pixels {
        (layout.content_height() - self.inner().size.height).max(Pixels::ZERO)
    }

    /// The rows the on-screen viewport shows, for page movement.
    fn page_rows(&self, layout: &Layout) -> usize {
        ((self.inner().size.height / layout.line_height()).floor() as usize).max(1)
    }

    /// The offset and row under a point in the window. A point above or below
    /// the rows lands on the first or last row; below the text, at its end.
    fn hit(&self, layout: &Layout, position: Point<Pixels>) -> (usize, Affinity) {
        let Some(metrics) = &self.metrics else {
            return (0, Affinity::Downstream);
        };
        let content_y = position.y - metrics.text_origin.y + self.scroll_y;
        if content_y >= layout.content_height() {
            return (self.text().len(), Affinity::Upstream);
        }
        let row = ((content_y.max(Pixels::ZERO) / layout.line_height()).floor() as usize)
            .min(layout.row_count() - 1);
        let offset = self.grapheme_boundary_in_row(
            layout,
            row,
            layout.offset_in_row(row, position.x - metrics.text_origin.x),
        );
        (offset, row_affinity(layout, row, offset))
    }

    /// The grapheme boundary at or before `offset`, kept within the logical
    /// line of `row`. The editing core never scans from the start of the text.
    fn grapheme_boundary_in_row(&self, layout: &Layout, row: usize, offset: usize) -> usize {
        let line = layout.line_range_of_row(row);
        self.editing
            .grapheme_boundary(offset.clamp(line.start, line.end))
    }

    /// The window rectangle of the caret at `offset` in `row`.
    fn caret_bounds(&self, layout: &Layout, row: usize, offset: usize) -> Bounds<Pixels> {
        let origin = self.row_origin(layout, row);
        Bounds::new(
            point(origin.x + layout.x_in_row(row, offset), origin.y),
            size(CARET_WIDTH, layout.line_height()),
        )
    }

    /// The window position of a row's start, with the scroll applied.
    fn row_origin(&self, layout: &Layout, row: usize) -> Point<Pixels> {
        let origin = self
            .metrics
            .as_ref()
            .map_or_else(Point::default, |metrics| metrics.text_origin);
        point(
            origin.x,
            origin.y + layout.line_height() * row as f32 - self.scroll_y,
        )
    }

    /// One rectangle per visual row of `range` among `rows`, in row order, at
    /// most `limit` of them. A selected hard break shows as a small space at
    /// its row's end.
    fn fragments(
        &self,
        layout: &Layout,
        range: Range<usize>,
        rows: Range<usize>,
        limit: usize,
    ) -> Vec<Bounds<Pixels>> {
        let break_width = layout.line_height() * 0.3;
        // Rows need not be in byte order (right-to-left text): each candidate
        // row is intersected with the range.
        let holding = layout.rows_holding(&range);
        let mut fragments = Vec::new();
        for row in holding.start.max(rows.start)..holding.end.min(rows.end) {
            if fragments.len() == limit {
                break;
            }
            let extent = layout.row_range(row);
            let start = range.start.max(extent.start);
            let end = range.end.min(extent.end);
            // The break cell belongs to the row that ends the line, drawn at
            // its visual end, when the range holds the line's `LF`. A
            // right-to-left row's byte extent need not end at the `LF`.
            let selects_break = layout.ends_with_break(row) && {
                let lf = layout.line_range_of_row(row).end;
                range.start <= lf && range.end > lf
            };
            let intersects = start < end;
            if !intersects && !selects_break && !(extent.is_empty() && range.is_empty()) {
                continue;
            }
            let origin = self.row_origin(layout, row);
            let (left, mut right) = if intersects {
                let left = layout.x_in_row(row, start);
                (left, layout.x_in_row(row, end).max(left))
            } else if selects_break {
                let end = layout.row_width(row);
                (end, end)
            } else {
                let at = layout.x_in_row(row, start);
                (at, at)
            };
            if selects_break {
                right = right.max(layout.row_width(row)) + break_width;
            }
            fragments.push(Bounds::new(
                point(origin.x + left, origin.y),
                // ui-rules: 1 px selection line for an empty fragment
                size((right - left).max(px(1.)), layout.line_height()),
            ));
        }
        fragments
    }

    /// Lays out the text for this frame and works out what to paint.
    fn prepare_frame(
        &mut self,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        style: (Font, Pixels, Pixels),
        padding: gpui::Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        let (font, font_size, line_height) = style;
        let (padding_x, padding_y) = (padding.width, padding.height);
        // The viewport is what is on screen: the bounds given, clipped by the
        // parents, without the padding.
        let viewport = bounds.intersect(&clip);
        let top = bounds.top().max(clip.top()) + padding_y;
        let bottom = (bounds.bottom().min(clip.bottom()) - padding_y).max(top);
        let inner = Bounds::from_corners(
            point(bounds.left() + padding_x, top),
            point(
                (bounds.right() - padding_x).max(bounds.left() + padding_x),
                bottom,
            ),
        );
        let width =
            (bounds.size.width - padding_x * 2. - CARET_WIDTH).max(Space::S2.px(window, cx));
        if self
            .metrics
            .as_ref()
            .is_some_and(|metrics| metrics.width != width)
        {
            // A reflow keeps the caret in view.
            self.reveal = true;
        }
        let colors = cx.theme().colors();
        self.metrics = Some(Metrics {
            font,
            font_size,
            line_height,
            color: if self.disabled {
                colors.text_disabled
            } else {
                colors.editor_foreground
            },
            width,
            viewport,
            // Rows are placed from the on-screen inner top, so a parent that
            // clips the top still lets the first rows scroll into view.
            text_origin: point(bounds.left() + padding_x, inner.top()),
            inner,
        });
        self.fragments_computed = 0;
        let Some(layout) = self.layout(window) else {
            return Frame {
                layout: None,
                origin: inner.origin,
                clip: inner,
                visible_rows: 0..0,
                selection: Vec::new(),
                caret: None,
                hitbox: None,
            };
        };
        let cursor = self.editing.cursor();
        let caret_row = layout.row_of(cursor, self.affinity());
        let max_scroll = self.max_scroll(&layout);
        if std::mem::take(&mut self.reveal) {
            let top = layout.line_height() * caret_row as f32;
            if top < self.scroll_y {
                self.scroll_y = top;
            } else if top + layout.line_height() > self.scroll_y + inner.size.height {
                self.scroll_y = top + layout.line_height() - inner.size.height;
            }
            tracing::trace!(scroll_y = f32::from(self.scroll_y), "text area reveal");
        }
        self.scroll_y = self.scroll_y.clamp(Pixels::ZERO, max_scroll);
        let first_row = (self.scroll_y / layout.line_height()).floor() as usize;
        let last_row = ((self.scroll_y + inner.size.height) / layout.line_height()).ceil() as usize;
        let visible_rows = first_row.min(layout.row_count())..last_row.min(layout.row_count());

        let player = cx.theme().players().local();
        let selection = self.editing.selection();
        let selection_quads = if self.disabled || selection.is_empty() {
            Vec::new()
        } else {
            let fragments = self.fragments(&layout, selection, visible_rows.clone(), usize::MAX);
            self.fragments_computed = fragments.len();
            fragments
                .into_iter()
                .map(|fragment| fill(fragment, player.selection))
                .collect()
        };
        let caret = (!self.disabled
            && self.editing.selection().is_empty()
            && self.focused
            && (self.blink_on || crate::reduced_motion(cx)))
        .then(|| fill(self.caret_bounds(&layout, caret_row, cursor), player.cursor));
        self.sync_a11y(layout.clone());
        Frame {
            origin: point(bounds.left() + padding_x, inner.top() - self.scroll_y),
            clip: inner,
            layout: Some(layout),
            visible_rows,
            selection: selection_quads,
            caret,
            hitbox: None,
        }
    }

    fn target(&mut self, motion: Motion, window: &Window) -> Option<(usize, Affinity)> {
        let cursor = self.editing.cursor();
        let text_len = self.text().len();
        Some(match motion {
            Motion::Left => (self.editing.previous_grapheme(cursor), Affinity::Downstream),
            Motion::Right => (self.editing.next_grapheme(cursor), Affinity::Upstream),
            Motion::WordLeft => (self.editing.previous_word(cursor), Affinity::Downstream),
            Motion::WordRight => (self.editing.next_word(cursor), Affinity::Upstream),
            Motion::TextStart => (0, Affinity::Downstream),
            Motion::TextEnd => (text_len, Affinity::Upstream),
            Motion::RowStart | Motion::RowEnd => {
                let layout = self.layout(window)?;
                let row = layout.row_range(layout.row_of(cursor, self.affinity()));
                match motion {
                    Motion::RowStart => (row.start, Affinity::Downstream),
                    _ => (row.end, Affinity::Upstream),
                }
            }
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => {
                let layout = self.layout(window)?;
                let row = layout.row_of(cursor, self.affinity());
                let x = *self
                    .preferred_x
                    .get_or_insert_with(|| layout.x_in_row(row, cursor));
                let rows = match motion {
                    Motion::Up | Motion::Down => 1,
                    _ => self.page_rows(&layout),
                };
                let up = matches!(motion, Motion::Up | Motion::PageUp);
                let target = if up {
                    row.saturating_sub(rows)
                } else {
                    (row + rows).min(layout.row_count() - 1)
                };
                if target == row {
                    // No row further that way. macOS goes to the edge of the
                    // text, as native text views do; elsewhere the caret stays.
                    return Some(if !cfg!(target_os = "macos") {
                        (cursor, self.affinity())
                    } else if up {
                        (0, Affinity::Downstream)
                    } else {
                        (text_len, Affinity::Upstream)
                    });
                }
                let offset =
                    self.grapheme_boundary_in_row(&layout, target, layout.offset_in_row(target, x));
                (offset, row_affinity(&layout, target, offset))
            }
        })
    }

    fn go(&mut self, motion: Motion, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !motion.is_vertical() {
            self.preferred_x = None;
        }
        let selection = self.editing.selection();
        if !select && !selection.is_empty() && matches!(motion, Motion::Left | Motion::Right) {
            // Leaving a selection sideways lands on its edge.
            let (edge, affinity) = match motion {
                Motion::Left => (selection.start, Affinity::Downstream),
                _ => (selection.end, Affinity::Upstream),
            };
            self.editing.move_to(edge);
            self.set_affinity(affinity);
        } else if let Some((target, affinity)) = self.target(motion, window) {
            if !select {
                self.editing.move_to(target);
            } else if cfg!(target_os = "macos")
                && matches!(motion, Motion::TextStart | Motion::TextEnd)
            {
                // As native macOS text views do, the selection grows to the
                // edge of the text from its far end.
                let far = match motion {
                    Motion::TextStart => selection.end.max(self.editing.cursor()),
                    _ => selection.start.min(self.editing.cursor()),
                };
                self.editing.move_to(far);
                self.editing.select_to(target);
            } else {
                self.editing.select_to(target);
            }
            self.set_affinity(affinity);
        }
        self.reveal = true;
        window.notify_text_selection_changed(&self.focus);
        self.show_cursor(cx);
    }

    /// Scrolls to the start or the end of the text without moving the caret.
    fn scroll_to(&mut self, end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout(window) else {
            return;
        };
        self.scroll_y = if end {
            self.max_scroll(&layout)
        } else {
            Pixels::ZERO
        };
        tracing::trace!(scroll_y = f32::from(self.scroll_y), "text area scrolled");
        cx.notify();
    }

    fn delete(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        // The range is worked out without moving the selection, so that undo
        // restores the caret as it was.
        let selection = self.editing.selection();
        let range = if selection.is_empty() {
            let Some((target, _)) = self.target(motion, window) else {
                return;
            };
            let cursor = self.editing.cursor();
            cursor.min(target)..cursor.max(target)
        } else {
            selection
        };
        let start = self.editing.grapheme_boundary(range.start);
        let end = if self.editing.grapheme_boundary(range.end) == range.end {
            range.end
        } else {
            self.editing.next_grapheme(range.end)
        };
        self.edit("delete", Some(start..end), "", Edit::Other, window, cx);
        if matches!(motion, Motion::Left | Motion::WordLeft) {
            // The caret takes the row of the deleted text, which began where
            // the caret now is.
            self.set_affinity(Affinity::Downstream);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.editing.selection();
        if selection.is_empty() {
            return false;
        }
        tracing::debug!(copied_len = selection.len(), "copied");
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.editing.text()[selection].to_owned(),
        ));
        true
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable() {
            self.edit("newline", None, "\n", Edit::Other, window, cx);
        }
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if self.editing.marked().is_some() {
            return;
        }
        let _group = tracing::info_span!("text-area-confirm").entered();
        tracing::debug!(text_len = self.text().len(), "confirmed");
        cx.emit(TextInputEvent::Confirmed);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only && self.copy(cx) {
            self.editing.unmark();
            self.edit(
                "cut",
                Some(self.editing.selection()),
                "",
                Edit::Other,
                window,
                cx,
            );
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || self.disabled {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = normalize(&text);
            self.edit("paste", None, &text, Edit::Other, window, cx);
        }
    }

    fn history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let kind = if undo { "undo" } else { "redo" };
        let _group = tracing::info_span!("text-area-edit", kind).entered();
        // The selection and the caret's row come back with the text.
        let done = if undo {
            self.editing.undo()
        } else {
            self.editing.redo()
        };
        tracing::debug!(
            text_len = self.text().len(),
            history_len = self.editing.history_bytes(),
            done,
            "history"
        );
        if done {
            self.edited(true, window, cx);
        }
    }

    /// Selects the entire editable or read-only value.
    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let end = self.text().len();
        self.editing.select(0..end);
        self.set_affinity(Affinity::Upstream);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Replaces the value as an edit, from assistive technology.
    fn set_value_from_assistive_technology(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = normalize(&value);
        if !self.editable() || value == self.text() {
            return;
        }
        self.edit(
            "a11y",
            Some(0..self.text().len()),
            &value,
            Edit::Other,
            window,
            cx,
        );
    }

    pub(crate) fn prepare_menu(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::text_input::context_menu::PreparedMenu> {
        let layout = self.layout(window);
        if let Some(position) = position
            && let Some(layout) = layout.as_ref()
        {
            let (offset, affinity) = self.hit(layout, position);
            let selection = self.editing.selection();
            let content_y = position.y - self.inner().top() + self.scroll_y;
            let row = (content_y.max(Pixels::ZERO) / layout.line_height()).floor() as usize;
            let inside = !selection.is_empty()
                && self
                    .fragments(layout, selection, row..row + 1, 1)
                    .iter()
                    .any(|fragment| fragment.contains(&position));
            if !inside {
                self.editing.move_to(offset);
                self.preferred_x = None;
                self.set_affinity(affinity);
                window.notify_text_selection_changed(&self.focus);
                self.show_cursor(cx);
            }
        }
        window.focus(&self.focus, cx);
        Some(crate::text_input::context_menu::PreparedMenu {
            focus: self.focus.clone(),
            enabled: self.editing.menu_items(!self.read_only, false),
            anchor: layout.map(|layout| {
                let cursor = self.editing.cursor();
                self.caret_bounds(&layout, layout.row_of(cursor, self.affinity()), cursor)
            }),
        })
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.control_click(event, cx) {
            return;
        }
        window.focus(&self.focus, cx);
        let Some(layout) = self.layout(window) else {
            return;
        };
        self.selecting = true;
        self.drag_position = None;
        self.preferred_x = None;
        let (offset, affinity) = self.hit(&layout, event.position);
        if event.modifiers.shift {
            self.editing.select_to(offset);
        } else if event.click_count == 2 {
            // A word never reaches over a hard break.
            let line = layout.line_range(offset);
            let word = self.editing.word_at(offset);
            let start = word.start.clamp(line.start, line.end);
            self.editing.select(start..word.end.clamp(start, line.end));
        } else {
            self.editing.move_to(offset);
        }
        self.set_affinity(affinity);
        window.notify_text_selection_changed(&self.focus);
        self.show_cursor(cx);
    }

    /// Extends the selection while dragging. Past the viewport's top or
    /// bottom it scrolls, and keeps scrolling while the pointer is held there.
    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.drag_position = Some(event.position);
        let outside = self.drag_step(window, cx);
        if outside && self.autoscroll.is_none() {
            self.autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTOSCROLL).await;
                    let going = this
                        .update(cx, |this, cx| {
                            if !this.selecting {
                                return false;
                            }
                            // The value can change between frames. A layout of
                            // an older value could slice it at stale offsets:
                            // skip this tick and go on after the next draw.
                            let Some(layout) = this
                                .layout
                                .clone()
                                .filter(|layout| layout.key.revision == this.revision)
                            else {
                                tracing::trace!("text area autoscroll waits for layout");
                                return true;
                            };
                            let outside = this.drag_to(&layout, cx);
                            if !outside {
                                this.autoscroll = None;
                            }
                            outside
                        })
                        .unwrap_or(false);
                    if !going {
                        break;
                    }
                }
            }));
        }
    }

    /// One step of a drag. Returns whether the pointer is outside the
    /// viewport's rows.
    fn drag_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(layout) = self.layout(window) else {
            return false;
        };
        let outside = self.drag_to(&layout, cx);
        window.notify_text_selection_changed(&self.focus);
        outside
    }

    /// Scrolls by how far the pointer is past the viewport, then selects to
    /// the pointer held inside it, so the overflow counts once.
    fn drag_to(&mut self, layout: &Layout, cx: &mut Context<Self>) -> bool {
        let (Some(position), Some(inner)) =
            (self.drag_position, self.metrics.as_ref().map(|m| m.inner))
        else {
            return false;
        };
        let past = if position.y > inner.bottom() {
            position.y - inner.bottom()
        } else if position.y < inner.top() {
            position.y - inner.top()
        } else {
            Pixels::ZERO
        };
        if past != Pixels::ZERO {
            self.scroll_y = (self.scroll_y + past).clamp(Pixels::ZERO, self.max_scroll(layout));
            tracing::trace!(scroll_y = f32::from(self.scroll_y), "text area drag scroll");
        }
        // Keep the pointer inside the viewport’s exclusive lower edge.
        let last_y = Pixels::from(f32::from(inner.bottom()).next_down());
        let held = point(
            position.x,
            position.y.clamp(inner.top(), last_y.max(inner.top())),
        );
        let (offset, affinity) = self.hit(layout, held);
        self.editing.select_to(offset);
        self.set_affinity(affinity);
        self.show_cursor(cx);
        past != Pixels::ZERO
    }

    fn stop_drag(&mut self) {
        self.selecting = false;
        self.drag_position = None;
        self.autoscroll = None;
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.stop_drag();
    }

    /// Scrolls the view, not the caret. At the scroll limit, the wheel goes on
    /// to the parent.
    fn scroll_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout(window) else {
            return;
        };
        let delta = event.delta.pixel_delta(layout.line_height()).y;
        let scroll_y = (self.scroll_y - delta).clamp(Pixels::ZERO, self.max_scroll(&layout));
        if scroll_y != self.scroll_y {
            self.scroll_y = scroll_y;
            tracing::trace!(scroll_y = f32::from(scroll_y), "text area wheel");
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// The affinity of `offset` placed in `row`: the row's end belongs to the row
/// before a soft break, its start to the row after it.
fn row_affinity(layout: &Layout, row: usize, offset: usize) -> Affinity {
    let range = layout.row_range(row);
    if offset == range.end && offset != range.start {
        Affinity::Upstream
    } else {
        Affinity::Downstream
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.editing.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.editing.selection()),
            reversed: self.editing.reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range_utf16);
        self.editing.select(range);
        self.set_affinity(Affinity::Downstream);
        self.preferred_x = None;
        window.notify_text_selection_changed(&self.focus);
        self.show_cursor(cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.editing.text().len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.editing
            .marked()
            .map(|range| self.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.marked().is_none() {
            return;
        }
        let _group = tracing::info_span!("text-area-edit", kind = "ime").entered();
        self.editing.unmark();
        tracing::debug!(text_len = self.text().len(), "composition ended");
        self.edited(false, window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || self.disabled {
            return;
        }
        let composing = self.editing.marked().is_some();
        let range = range_utf16.map(|range| self.range_from_utf16(&range));
        let text = normalize(new_text);
        // One typed character joins the typing before it in the undo history;
        // a space starts the next word's entry.
        let mut graphemes = text.as_str().graphemes(true);
        let single = graphemes
            .next()
            .filter(|g| *g != "\n" && graphemes.next().is_none());
        let edit = match single {
            Some(g) if g.chars().all(char::is_whitespace) => Edit::TypingStart,
            Some(_) => Edit::Typing,
            None => Edit::Other,
        };
        let kind = if composing { "ime" } else { "type" };
        self.edit(kind, range, &text, edit, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || self.disabled {
            return;
        }
        let _group = tracing::info_span!("text-area-edit", kind = "ime").entered();
        let range = range_utf16.map(|range| self.range_from_utf16(&range));
        // The selection inside the new text is mapped through normalization.
        let (text, selected) = normalize_mapped(new_text, new_selected_range_utf16.clone());
        let selected = new_selected_range_utf16.map(|_| selected);
        let target = range
            .clone()
            .or(self.editing.marked())
            .unwrap_or(self.editing.selection());
        let changed = self.editing.text()[target] != *text;
        self.editing.compose_bytes(range, &text, selected);
        tracing::debug!(
            marked_len = text.len(),
            text_len = self.text().len(),
            changed,
            "composing"
        );
        if !text.is_empty() {
            self.set_affinity(Affinity::Upstream);
        }
        self.edited(changed, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // The IME places its candidate window at the caret, or at the first
        // fragment of the range: only that one is computed.
        let layout = self.layout(window)?;
        let range = self.range_from_utf16(&range_utf16);
        if range.is_empty() {
            let affinity = if range.start == self.editing.cursor() {
                self.affinity()
            } else {
                Affinity::Downstream
            };
            let row = layout.row_of(range.start, affinity);
            return Some(self.caret_bounds(&layout, row, range.start));
        }
        // Only the fragment of the row holding the start is computed.
        let row = layout.row_of(range.start, Affinity::Downstream);
        self.fragments(&layout, range.clone(), row..row + 1, 1)
            .into_iter()
            .next()
            .or_else(|| {
                // The start's row shows nothing of it, for example a range
                // of only a right-to-left line's `LF`: look through the rows
                // of the lines it spans.
                let rows = layout.rows_holding(&range);
                self.fragments(&layout, range, rows, 1).into_iter().next()
            })
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let Some(layout) = self.layout(window) else {
            return Vec::new();
        };
        let range = self.range_from_utf16(&range_utf16);
        if range.is_empty() {
            return self
                .bounds_for_range(range_utf16, bounds, window, cx)
                .into_iter()
                .collect();
        }
        let rows = 0..layout.row_count();
        self.fragments(&layout, range, rows, usize::MAX)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout(window)?;
        if !self.metrics.as_ref()?.viewport.contains(&point) {
            return None;
        }
        let (offset, _) = self.hit(&layout, point);
        Some(self.offset_to_utf16(offset))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.disabled && !self.read_only
    }
}

impl Render for TextArea {
    // The concrete type lets a caller keep the element past the borrows, for
    // example to read its accessibility metadata.
    #[allow(
        refining_impl_trait,
        reason = "the rendered element is read without the window's borrow"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let font = crate::ui_font(cx);
        let font_size = crate::LabelSize::Default
            .rems()
            .to_pixels(crate::ui_font_size(cx));
        let line_height = (font_size * 1.618).round();
        let padding = if crate::text_field::frame_owns_inset() {
            gpui::Size::default()
        } else {
            size(Space::S8.px(window, cx), Space::S4.px(window, cx))
        };
        let (padding_x, padding_y) = (padding.width, padding.height);
        let height = line_height * self.rows as f32 + padding_y * 2.;
        let go = |motion: Motion, select: bool| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.go(motion, select, window, cx)
            }
        };
        macro_rules! on {
            ($element:expr, $($action:ty => $handler:expr),+ $(,)?) => {
                $element$(.on_action(cx.listener({
                    let handler = $handler;
                    move |this, _: &$action, window, cx| handler(this, window, cx)
                })))+
            };
        }
        let view = cx.weak_entity();
        let read_only = self.read_only;
        let disabled = self.disabled;
        let show_placeholder = self.text().is_empty() && !self.placeholder.is_empty();
        let area = div()
            .id(ElementId::View(cx.entity_id()))
            .debug_selector(|| "yard-text-area".into())
            .key_context(KEY_CONTEXT)
            .when(!disabled, |area| area.track_focus(&self.focus))
            .relative()
            .role(Role::MultilineTextInput)
            .aria_label(self.accessible_name())
            .when(!self.placeholder.is_empty(), |area| {
                area.aria_placeholder(self.placeholder.clone())
            })
            .aria_value(self.a11y_value())
            .when(!read_only && !disabled, |area| {
                area.on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
                    if let Some(ActionData::Value(value)) = data {
                        let _ = view.update(cx, |area, cx| {
                            area.set_value_from_assistive_technology(value.to_string(), window, cx);
                        });
                    }
                })
            })
            .a11y_synthetic_children({
                let a11y = self.a11y.clone();
                move |builder| {
                    if read_only {
                        builder.parent_node().set_read_only();
                    }
                    if disabled {
                        builder.parent_node().set_disabled();
                    }
                    // Only copies the prepared run nodes.
                    let published = a11y
                        .borrow_mut()
                        .nodes(|key| builder.synthetic_node_id(key));
                    if let Some((nodes, selection)) = published {
                        for (id, node) in nodes {
                            builder.push_child(id, node);
                        }
                        if let Some(selection) = selection {
                            builder.parent_node().set_text_selection(selection);
                        }
                    }
                }
            })
            .w_full()
            .font(font)
            .map(|area| editor_text(area, font_size, line_height))
            .child(
                div()
                    .debug_selector(|| "yard-text-area-viewport".into())
                    .relative()
                    .w_full()
                    .h(height)
                    .overflow_hidden()
                    .child(TextAreaElement {
                        area: cx.entity(),
                        padding,
                    })
                    .when(show_placeholder, |viewport| {
                        let colors = cx.theme().colors();
                        viewport.child(
                            div()
                                .debug_selector(|| "yard-text-area-placeholder".into())
                                .absolute()
                                .top(padding_y)
                                .left(padding_x)
                                .right(padding_x)
                                .text_color(if disabled {
                                    colors.text_disabled
                                } else {
                                    colors.text_placeholder
                                })
                                .child(self.placeholder.clone()),
                        )
                    }),
            );
        if disabled {
            return area
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .on_a11y_action(AccessibleAction::Focus, |_, _, _| {});
        }
        let area = area
            .on_a11y_action(AccessibleAction::SetTextSelection, {
                let view = cx.weak_entity();
                move |data, window, cx| {
                    if let Some(ActionData::SetTextSelection(selection)) = data {
                        let selection = *selection;
                        let _ = view.update(cx, |area, cx| {
                            area.set_a11y_selection_by_id(selection, window, cx);
                        });
                    }
                }
            })
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all(window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll_wheel));
        let editor = on!(area,
            Left => go(Motion::Left, false),
            Right => go(Motion::Right, false),
            SelectLeft => go(Motion::Left, true),
            SelectRight => go(Motion::Right, true),
            WordLeft => go(Motion::WordLeft, false),
            WordRight => go(Motion::WordRight, false),
            SelectWordLeft => go(Motion::WordLeft, true),
            SelectWordRight => go(Motion::WordRight, true),
            Up => go(Motion::Up, false),
            Down => go(Motion::Down, false),
            SelectUp => go(Motion::Up, true),
            SelectDown => go(Motion::Down, true),
            PageUp => go(Motion::PageUp, false),
            PageDown => go(Motion::PageDown, false),
            SelectPageUp => go(Motion::PageUp, true),
            SelectPageDown => go(Motion::PageDown, true),
            RowStart => go(Motion::RowStart, false),
            RowEnd => go(Motion::RowEnd, false),
            SelectRowStart => go(Motion::RowStart, true),
            SelectRowEnd => go(Motion::RowEnd, true),
            TextStart => go(Motion::TextStart, false),
            TextEnd => go(Motion::TextEnd, false),
            SelectTextStart => go(Motion::TextStart, true),
            SelectTextEnd => go(Motion::TextEnd, true),
            ScrollToStart => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.scroll_to(false, window, cx)
            },
            ScrollToEnd => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.scroll_to(true, window, cx)
            },
            Backspace => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.delete(Motion::Left, window, cx)
            },
            Delete => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.delete(Motion::Right, window, cx)
            },
            DeleteWordBackward => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.delete(Motion::WordLeft, window, cx)
            },
            Copy => |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.copy(cx);
            },
            Undo => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.history(true, window, cx)
            },
            Redo => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.history(false, window, cx)
            },
        )
        .when(
            self.focus.is_focused(window) && window.last_input_was_keyboard(),
            |area| area.child(crate::button::focus_ring(cx)),
        );
        crate::text_input::context_menu::editor_menu(
            editor,
            cx.weak_entity(),
            &self.menu,
            Self::prepare_menu,
            cx,
        )
    }
}
