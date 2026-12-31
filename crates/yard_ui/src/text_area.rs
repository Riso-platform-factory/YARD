//! A multi-line text input. It wraps at the viewport's width, scrolls
//! vertically, and shares `TextInput`'s editing core: the value, the
//! selection, IME composition, and undo.

mod element;
pub(crate) mod layout;
pub(crate) mod runs;

use crate::text_input::completion;
use crate::text_input::{
    editing::{Direction, Edit, Editing, HistoryLimit},
    history_actions::{Redo, Undo},
    track_text_history_target,
};
use element::{Frame, TextAreaElement};
use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, Context, Div, ElementId, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollEvent, SharedString, Stateful, Subscription, Task,
    UTF16Selection, Window, accesskit::ActionData, div, fill, point, prelude::*, size,
};
pub use layout::Affinity;
use layout::{Layout, LayoutKey, Motion};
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
    editor_spellcheck::EditorSpellcheck,
    scroll::Reveal,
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
        ]
    );
}
use actions::*;

/// Registers the platform's multi-line editing keys in the `TextArea` context.
pub fn bind_text_area_keys(cx: &mut App) {
    completion::bind_keys(cx);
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
            let context = if action.as_any().is::<Undo>() || action.as_any().is::<Redo>() {
                "TextArea && !Shell"
            } else {
                KEY_CONTEXT
            };
            yard_keymap::BindingSpec::new(
                keys,
                action,
                Some(context),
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
    completion: completion::State,
    completion_input: Option<bool>,
    pub(crate) spelling: EditorSpellcheck,
    focus: FocusHandle,
    pub(crate) menu: crate::text_input::context_menu::Options,
    editing: Editing,
    label: Option<SharedString>,
    placeholder: SharedString,
    rows: usize,
    auto_height: Option<(usize, Option<usize>)>,
    shown_rows: Option<usize>,
    measured_wrap_width: Option<Pixels>,
    /// Smallest-width measurements can also be content-sizing probes. Keep
    /// them from evicting the layout used to paint the final width.
    narrow_layout: Option<Rc<Layout>>,
    bad_height_warned: bool,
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
            track_text_history_target(&focus, cx),
            cx.on_focus(&focus, window, |this, _, cx| {
                this.focused = true;
                this.show_cursor(false, cx);
            }),
            cx.on_blur(&focus, window, |this, window, cx| {
                if this.completion.open() || this.completion.pending() {
                    // Focus callbacks can run after this frame was drawn.
                    let view = cx.weak_entity();
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                    this.completion.close("blur", cx);
                }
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
            completion: completion::State::new(window.window_handle().window_id()),
            completion_input: None,
            editing: Editing::with_history_limit(HISTORY),
            label: None,
            placeholder: SharedString::default(),
            rows: DEFAULT_ROWS,
            auto_height: None,
            shown_rows: None,
            measured_wrap_width: None,
            narrow_layout: None,
            bad_height_warned: false,
            read_only: false,
            disabled: false,
            preferred_x: None,
            scroll_y: Pixels::ZERO,
            reveal: false,
            revision: 0,
            spelling: EditorSpellcheck::default(),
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
        self.auto_height = None;
        self
    }

    /// Fixes the viewport height to a number of rows.
    pub fn set_rows(&mut self, rows: usize, cx: &mut Context<Self>) {
        self.rows = rows.max(1);
        self.auto_height = None;
        self.reveal = true;
        cx.notify();
    }

    /// Grows with wrapped content, optionally up to a row limit.
    pub fn auto_height(mut self, min_rows: usize, max_rows: Option<usize>) -> Self {
        self.configure_auto_height(min_rows, max_rows);
        self
    }

    /// Changes the growing viewport limits.
    pub fn set_auto_height(
        &mut self,
        min_rows: usize,
        max_rows: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.configure_auto_height(min_rows, max_rows);
        self.reveal = true;
        cx.notify();
    }

    fn configure_auto_height(&mut self, min_rows: usize, max_rows: Option<usize>) {
        let min_rows = min_rows.max(1);
        if max_rows.is_some_and(|max| max < min_rows) {
            tracing::warn!(min_rows, max_rows, "text area maximum rows below minimum");
            if !self.bad_height_warned {
                self.bad_height_warned = true;
                log::warn!("text area maximum rows below minimum; using minimum");
            }
        }
        self.auto_height = Some((min_rows, max_rows.map(|max| max.max(min_rows))));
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
        if self.read_only == read_only {
            return;
        }
        if read_only && self.editing.marked().is_some() {
            self.editing.unmark();
            self.revision += 1;
        }
        self.read_only = read_only;
        if read_only {
            self.completion.close("read-only", cx);
        }
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        cx.notify();
    }

    /// Cumulative character visits made by the completion scan.
    #[doc(hidden)]
    pub fn completion_chars_scanned(&self) -> usize {
        self.completion.chars_scanned
    }

    pub fn text(&self) -> &str {
        self.editing.text()
    }

    /// Replaces the value, forgets the undo history, puts the caret at the
    /// end, and scrolls to the top.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.completion.reset(cx);
        let _group = tracing::info_span!("text-area-set").entered();
        let text = normalize(&text.into());
        let changed = self.text() != text;
        tracing::debug!(text_len = text.len(), changed, "set");
        self.editing.set_text(text);
        self.spelling.changed(cx);
        self.revision += 1;
        self.preferred_x = None;
        // A loaded value is shown from its first row. The caret, at the end,
        // is revealed by the next edit or movement.
        self.scroll_y = Pixels::ZERO;
        self.reveal = false;
        self.show_cursor(false, cx);
        if changed {
            self.changed(cx);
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

    /// The number of visual rows at the last laid-out width, in constant time.
    /// Returns zero before the first layout.
    pub fn visual_row_count(&self) -> usize {
        self.layout.as_ref().map_or(0, |layout| layout.row_count())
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

    /// Bytes segmented to construct revision indexes, separate from cursor traversal.
    #[doc(hidden)]
    pub fn grapheme_index_bytes_scanned(&self) -> usize {
        self.editing.grapheme_index_bytes_scanned()
    }

    /// Bytes examined by uncached grapheme cursor traversal, in total.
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
        let cursor = self.editing.cursor();
        let anchor = self.editing.anchor();
        let mut a11y = self.a11y.borrow_mut();
        let rows = layout.row_count();
        a11y.set_source(layout, value, self.revision, rows);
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
        use gpui::accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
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
            tree: Some(TreeInfo::new(root)),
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
        self.change_selection(Reveal::Nearest, window, cx, |editing| {
            editing.move_to(anchor);
            editing.select_to(focus);
            editing.set_upstream(affinity == Affinity::Upstream);
        });
        tracing::debug!(
            selection_len = self.editing.selection().len(),
            "selection set"
        );
        true
    }

    fn affinity(&self) -> Affinity {
        if self.editing.upstream() {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        }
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

    fn change_selection<R>(
        &mut self,
        reveal: Reveal,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Editing) -> R,
    ) -> R {
        let (changed, result) = self.editing.change_selection(change);
        if changed {
            window.notify_text_selection_changed(&self.focus);
            self.selection_changed(reveal, false, window, cx);
        }
        result
    }

    fn selection_changed(
        &mut self,
        reveal: Reveal,
        allow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferred_x = None;
        if reveal == Reveal::Nearest {
            self.reveal = true;
        }
        window.invalidate_character_coordinates();
        self.show_cursor(allow, cx);
    }

    fn show_cursor(&mut self, allow: bool, cx: &mut Context<Self>) {
        completion::State::sync(self, allow, cx);
        self.blink_on = true;
        self.active = true;
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.failed.0.set(false);
        tracing::trace!(text_len = self.text().len(), "text changed");
        cx.emit(TextInputEvent::Changed);
    }

    /// After the value or the composition changed.
    fn edited(&mut self, changed: bool, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.spelling.changed(cx);
        self.revision += 1;
        window.notify_text_input_changed(&self.focus);
        self.selection_changed(Reveal::Nearest, allow, window, cx);
        if changed {
            self.changed(cx);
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
        let _group = tracing::trace_span!("text-area-edit", kind).entered();
        // At a soft break the caret stays on the row of the inserted text.
        let affinity = if text.is_empty() {
            self.affinity()
        } else {
            Affinity::Upstream
        };
        let range = self.editing.replacement_range(range);
        self.replace(range, text, edit, affinity, window, cx);
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        edit: Edit,
        affinity: Affinity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let allow = self
            .completion_input
            .take()
            .unwrap_or(matches!(edit, Edit::Typing | Edit::TypingStart));
        let before = self.text().len();
        let changed = if self.editing.is_empty_edit(&range, text) {
            false
        } else {
            if self.completion.provider.is_some() {
                self.completion.whitespace_input = text.chars().any(char::is_whitespace);
            }
            let changed = self.editing.replace(Some(range), text, edit);
            self.editing.set_upstream(affinity == Affinity::Upstream);
            self.edited(changed, allow, window, cx);
            changed
        };
        let after = self.text().len();
        tracing::trace!(
            inserted_len = text.len(),
            removed_len = before + text.len() - after,
            text_len = after,
            changed,
            "edited"
        );
    }

    pub(crate) fn spelling_eligible(&self) -> bool {
        !self.disabled && !self.read_only
    }

    fn editable(&self) -> bool {
        self.spelling_eligible() && self.editing.marked().is_none()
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
        self.cached_layout(key, window)
    }

    fn cached_layout(&mut self, key: LayoutKey, window: &Window) -> Option<Rc<Layout>> {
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
        if matches!(self.auto_height, Some((_, None))) {
            return Pixels::ZERO;
        }
        (layout.content_height() - self.inner().size.height).max(Pixels::ZERO)
    }

    /// The rows the on-screen viewport shows, for page movement.
    fn page_rows(&self, layout: &Layout) -> usize {
        let visible = if matches!(self.auto_height, Some((_, None))) {
            self.metrics
                .as_ref()
                .map_or_else(Bounds::default, |metrics| {
                    metrics.inner.intersect(&metrics.viewport)
                })
        } else {
            self.inner()
        };
        ((visible.size.height / layout.line_height()).floor() as usize).max(1)
    }

    fn hit(&self, layout: &Layout, position: Point<Pixels>) -> (usize, Affinity) {
        layout.hit(
            self.row_origin(layout, 0),
            position,
            &self.editing.boundaries(),
        )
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
        layout.row_origin(point(origin.x, origin.y - self.scroll_y), row)
    }

    fn fragments(
        &self,
        layout: &Layout,
        range: Range<usize>,
        rows: Range<usize>,
        limit: usize,
    ) -> Vec<Bounds<Pixels>> {
        layout.fragments(self.row_origin(layout, 0), range, rows, limit, true)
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
        let viewport = bounds.intersect(&clip);
        // Unlimited areas belong to their parent scroll region. Bounded and
        // fixed areas retain the visible viewport for their internal scrolling.
        let scroll_bounds = if matches!(self.auto_height, Some((_, None))) {
            bounds
        } else {
            viewport
        };
        let top = scroll_bounds.top() + padding_y;
        let bottom = (scroll_bounds.bottom() - padding_y).max(top);
        let inner = Bounds::from_corners(
            point(bounds.left() + padding_x, top),
            point(
                (bounds.right() - padding_x).max(bounds.left() + padding_x),
                bottom,
            ),
        );
        let width = self
            .auto_height
            .and(self.measured_wrap_width)
            .unwrap_or_else(|| {
                (bounds.size.width - padding_x * 2. - CARET_WIDTH).max(Space::S2.px(window, cx))
            });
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
            // Unlimited areas keep their layout origin as the parent scrolls;
            // bounded and fixed areas place rows from the visible inner top.
            text_origin: point(bounds.left() + padding_x, inner.top()),
            inner,
        });
        self.fragments_computed = 0;
        let Some(layout) = self.layout(window) else {
            self.spelling
                .update(self.spelling_eligible(), self.editing.text(), |_| {}, cx);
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
        if let Some((min, max)) = self.auto_height {
            let rows = layout.row_count().max(min).min(max.unwrap_or(usize::MAX));
            if self.shown_rows != Some(rows) {
                tracing::trace!(rows, "text-area-height");
                self.shown_rows = Some(rows);
            }
        } else {
            self.shown_rows = Some(self.rows);
        }
        let cursor = self.editing.cursor();
        let caret_row = layout.row_of(cursor, self.affinity());
        let max_scroll = self.max_scroll(&layout);
        if std::mem::take(&mut self.reveal) {
            if matches!(self.auto_height, Some((_, None))) {
                self.scroll_y = Pixels::ZERO;
                if self.focus.is_focused(window) {
                    window.request_autoscroll(self.caret_bounds(&layout, caret_row, cursor));
                }
            } else {
                let top = layout.line_height() * caret_row as f32;
                if top < self.scroll_y {
                    self.scroll_y = top;
                } else if top + layout.line_height() > self.scroll_y + inner.size.height {
                    self.scroll_y = top + layout.line_height() - inner.size.height;
                }
            }
            tracing::trace!(scroll_y = f32::from(self.scroll_y), "text area reveal");
        }
        self.scroll_y = self.scroll_y.clamp(Pixels::ZERO, max_scroll);
        let (first_row, last_row) = if matches!(self.auto_height, Some((_, None))) {
            let visible = inner.intersect(&viewport);
            (
                ((visible.top() - inner.top()) / layout.line_height())
                    .max(0.)
                    .floor() as usize,
                ((visible.bottom() - inner.top()) / layout.line_height())
                    .max(0.)
                    .ceil() as usize,
            )
        } else {
            (
                (self.scroll_y / layout.line_height()).floor() as usize,
                ((self.scroll_y + inner.size.height) / layout.line_height()).ceil() as usize,
            )
        };
        let visible_rows = first_row.min(layout.row_count())..last_row.min(layout.row_count());
        let origin = point(bounds.left() + padding_x, inner.top() - self.scroll_y);
        let effective_clip = inner.intersect(&viewport);
        self.spelling.update(
            self.spelling_eligible(),
            self.editing.text(),
            |ranges| {
                if self.editing.marked().is_none() {
                    layout.spelling_ranges(origin, effective_clip, visible_rows.clone(), ranges);
                }
            },
            cx,
        );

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
            origin,
            clip: inner,
            layout: Some(layout),
            visible_rows,
            selection: selection_quads,
            caret,
            hitbox: None,
        }
    }

    fn target(&mut self, motion: Motion, window: &Window) -> Option<(usize, Affinity)> {
        let layout = if motion.needs_layout() {
            self.layout(window)
        } else {
            None
        };
        let page_rows = layout.as_ref().map_or(1, |layout| self.page_rows(layout));
        let affinity = self.affinity();
        motion.target(
            &self.editing.boundaries(),
            layout.as_deref(),
            (self.editing.cursor(), affinity),
            &mut self.preferred_x,
            page_rows,
        )
    }

    fn go(&mut self, motion: Motion, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !motion.is_vertical() {
            self.preferred_x = None;
        }
        let selection = self.editing.selection();
        let (target, affinity) =
            if !select && !selection.is_empty() && matches!(motion, Motion::Left | Motion::Right) {
                // Leaving a selection sideways lands on its edge.
                match motion {
                    Motion::Left => (selection.start, Affinity::Downstream),
                    _ => (selection.end, Affinity::Upstream),
                }
            } else if let Some(target) = self.target(motion, window) {
                target
            } else {
                return;
            };
        let preferred_x = self.preferred_x;
        self.change_selection(Reveal::Nearest, window, cx, |editing| {
            if !select {
                editing.move_to(target);
            } else {
                if let Some(anchor) = motion.selection_anchor(selection) {
                    editing.move_to(anchor);
                }
                editing.select_to(target);
            }
            editing.set_upstream(affinity == Affinity::Upstream);
        });
        if motion.is_vertical() {
            self.preferred_x = preferred_x;
        }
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
        let (range, edit) = if selection.is_empty() {
            let Some((target, _)) = self.target(motion, window) else {
                return;
            };
            let cursor = self.editing.cursor();
            let edit = match motion {
                Motion::Left => Edit::Deleting(Direction::Backward),
                Motion::Right => Edit::Deleting(Direction::Forward),
                _ => Edit::Other,
            };
            (cursor.min(target)..cursor.max(target), edit)
        } else {
            (selection, Edit::Other)
        };
        let start = self.editing.grapheme_boundary(range.start);
        let end = if self.editing.grapheme_boundary(range.end) == range.end {
            range.end
        } else {
            self.editing.next_grapheme(range.end)
        };
        let _group = tracing::trace_span!("text-area-edit", kind = "delete").entered();
        let affinity = if start != end && matches!(motion, Motion::Left | Motion::WordLeft) {
            // The caret takes the row of the deleted text, which began where
            // the caret now is.
            Affinity::Downstream
        } else {
            self.affinity()
        };
        self.completion_input = Some(true);
        self.replace(start..end, "", edit, affinity, window, cx);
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
        let _group = tracing::trace_span!("text-area-edit", kind).entered();
        // The selection and the caret's row come back with the text.
        let done = if undo {
            self.editing.undo()
        } else {
            self.editing.redo()
        };
        tracing::trace!(
            text_len = self.text().len(),
            history_len = self.editing.history_bytes(),
            done,
            "history"
        );
        if done {
            self.edited(true, false, window, cx);
        }
    }

    /// Selects the entire editable or read-only value.
    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        self.change_selection(Reveal::Keep, window, cx, |editing| {
            editing.select(0..editing.text().len());
            editing.set_upstream(true);
        });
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
                self.change_selection(Reveal::Keep, window, cx, |editing| {
                    editing.move_to(offset);
                    editing.set_upstream(affinity == Affinity::Upstream);
                });
            }
        }
        window.focus(&self.focus, cx);
        let spelling = self.spelling.menu(
            |range| match position {
                Some(position) => layout
                    .as_ref()
                    .filter(|_| self.inner().contains(&position))
                    .is_some_and(|layout| {
                        let origin = self.row_origin(layout, 0);
                        let row = ((position.y - origin.y) / layout.line_height()).floor() as usize;
                        layout
                            .spelling_fragments(origin, range.clone(), row..row + 1)
                            .any(|(start, width)| (start.x..start.x + width).contains(&position.x))
                    }),
                None => (range.start..=range.end).contains(&self.editing.cursor()),
            },
            None,
            Self::replace_spelling,
            cx,
        );
        Some(crate::text_input::context_menu::PreparedMenu {
            focus: self.focus.clone(),
            enabled: self.editing.menu_items(!self.read_only, false),
            anchor: layout.map(|layout| {
                let cursor = self.editing.cursor();
                self.caret_bounds(&layout, layout.row_of(cursor, self.affinity()), cursor)
            }),
            spelling,
        })
    }

    fn replace_spelling(
        &mut self,
        range: Range<usize>,
        suggestion: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editable() {
            self.edit(
                "spelling",
                Some(range),
                &normalize(suggestion),
                Edit::Other,
                window,
                cx,
            );
        }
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
        let (offset, affinity) = self.hit(&layout, event.position);
        self.change_selection(Reveal::Keep, window, cx, |editing| {
            if event.modifiers.shift {
                editing.select_to(offset);
            } else {
                let (selection, text) = editing.pointer_selection();
                selection.begin(
                    offset,
                    event.click_count,
                    || layout.word_range(&text, offset),
                    || layout.line_range(offset),
                );
            }
            editing.set_upstream(affinity == Affinity::Upstream);
        });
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
            self.autoscroll = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTOSCROLL).await;
                    let going = this
                        .update_in(cx, |this, window, cx| {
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
                            let outside = this.drag_to(&layout, window, cx);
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
        self.drag_to(&layout, window, cx)
    }

    /// Scrolls by how far the pointer is past the viewport, then selects to
    /// the pointer held inside it, so the overflow counts once.
    fn drag_to(&mut self, layout: &Layout, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(position), Some(inner)) = (
            self.drag_position,
            self.metrics.as_ref().map(|m| {
                if matches!(self.auto_height, Some((_, None))) {
                    m.inner.intersect(&m.viewport)
                } else {
                    m.inner
                }
            }),
        ) else {
            return false;
        };
        let past = if position.y > inner.bottom() {
            position.y - inner.bottom()
        } else if position.y < inner.top() {
            position.y - inner.top()
        } else {
            Pixels::ZERO
        };
        let unlimited = matches!(self.auto_height, Some((_, None)));
        if past != Pixels::ZERO && !unlimited {
            self.scroll_y = (self.scroll_y + past).clamp(Pixels::ZERO, self.max_scroll(layout));
            tracing::trace!(scroll_y = f32::from(self.scroll_y), "text area drag scroll");
        }
        // Keep the pointer inside the viewport’s exclusive lower edge.
        let last_y = Pixels::from(f32::from(inner.bottom()).next_down());
        let held = point(
            position.x,
            position.y.clamp(inner.top(), last_y.max(inner.top())),
        );
        let (offset, affinity) = self.hit(layout, if unlimited { position } else { held });
        let reveal = if unlimited && past != Pixels::ZERO {
            Reveal::Nearest
        } else {
            Reveal::Keep
        };
        self.change_selection(reveal, window, cx, |editing| {
            let (selection, text) = editing.pointer_selection();
            selection.extend(
                offset,
                || layout.word_range(&text, offset),
                || layout.line_range(offset),
            );
            editing.set_upstream(affinity == Affinity::Upstream);
        });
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
        self.change_selection(Reveal::Keep, window, cx, |editing| {
            editing.select(range);
            editing.set_upstream(false);
        });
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
        let _group = tracing::trace_span!("text-area-edit", kind = "ime").entered();
        self.editing.unmark();
        tracing::trace!(text_len = self.text().len(), "composition ended");
        self.edited(false, true, window, cx);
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
        self.focused = self.focus.is_focused(window);
        let composing = self.editing.marked().is_some();
        let range = range_utf16
            .clone()
            .map(|range| self.range_from_utf16(&range));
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
        self.completion_input =
            Some((range_utf16.is_none() && (single.is_some() || text.is_empty())) || composing);
        let trigger_start = range
            .as_ref()
            .map_or(self.editing.selection().start, |r| r.start);
        if self.completion_input == Some(true)
            && (trigger_start == 0
                || self.text()[..trigger_start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || "([{".contains(c)))
            && new_text.chars().count() == 1
            && self
                .completion
                .provider
                .as_ref()
                .is_some_and(|p| p.triggers().contains(&new_text.chars().next().unwrap()))
        {
            self.completion.clear_suppression();
        }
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
        let _group = tracing::trace_span!("text-area-edit", kind = "ime").entered();
        let range = range_utf16.map(|range| self.range_from_utf16(&range));
        let replaced = self.editing.replacement_range(range.clone());
        self.completion.composition_replaces(&replaced);
        // The selection inside the new text is mapped through normalization.
        let (text, selected) = normalize_mapped(new_text, new_selected_range_utf16.clone());
        let selected = new_selected_range_utf16.map(|_| selected);
        let changed = self.text()[replaced.clone()] != text;
        let compose = |editing: &mut Editing| {
            editing.compose_bytes(range, &text, selected);
            if !text.is_empty() {
                editing.set_upstream(true);
            }
        };
        if !changed && self.editing.marked().as_ref() == Some(&replaced) {
            self.change_selection(Reveal::Nearest, window, cx, compose);
        } else {
            compose(&mut self.editing);
            self.edited(changed, false, window, cx);
        }
        tracing::trace!(
            marked_len = text.len(),
            text_len = self.text().len(),
            changed,
            "composing"
        );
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
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> completion::FieldContext<crate::a11y_producer::Produced<Stateful<Div>>> {
        completion::State::subscribe(self, cx);
        let font = crate::ui_font(cx);
        let font_size = crate::LabelSize::Default
            .rems()
            .to_pixels(crate::ui_font_size(cx));
        let line_height = (font_size * 1.618).round();
        let padding = if crate::text_field::in_field_frame() {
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
        let completion_popup = completion::popup(self, window, cx);
        let area = div()
            .id(ElementId::View(cx.entity_id()))
            .debug_selector(|| "yard-text-area".into())
            .key_context(
                if self.completion.open() && self.editing.marked().is_none() {
                    "TextCompletion"
                } else if self.completion.pending() && self.editing.marked().is_none() {
                    "TextCompletionPending"
                } else {
                    KEY_CONTEXT
                },
            )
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
            .w_full()
            .font(font)
            .map(|area| editor_text(area, font_size, line_height))
            .child(
                div()
                    .debug_selector(|| "yard-text-area-viewport".into())
                    .relative()
                    .w_full()
                    .when(self.auto_height.is_none(), |viewport| viewport.h(height))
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
            let area = area
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .on_a11y_action(AccessibleAction::Focus, |_, _, _| {});
            return completion::field_context(
                self.produced_area(
                    completion::listeners(area, cx).children(completion_popup),
                    cx.entity(),
                ),
                KEY_CONTEXT,
                self.completion.provider.is_some(),
            );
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
        let [undo, redo, ..] = self.editing.menu_items(self.editable(), false);
        let area = area
            .when(undo, |area| {
                area.on_action(cx.listener(|area, _: &Undo, window, cx| {
                    area.history(true, window, cx);
                }))
            })
            .when(redo, |area| {
                area.on_action(cx.listener(|area, _: &Redo, window, cx| {
                    area.history(false, window, cx);
                }))
            });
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
        )
        .when(
            !crate::text_field::field_frame_has_focus()
                && self.focus.is_focused(window)
                && window.last_input_was_keyboard(),
            |area| area.child(crate::button::focus_ring(cx)),
        );
        let area = crate::text_input::context_menu::editor_menu(
            editor,
            cx.weak_entity(),
            &self.menu,
            Self::prepare_menu,
            cx,
        );
        completion::field_context(
            self.produced_area(
                completion::listeners(area, cx).children(completion_popup),
                cx.entity(),
            ),
            KEY_CONTEXT,
            self.completion.provider.is_some(),
        )
    }
}

impl TextArea {
    fn produced_area(
        &self,
        area: Stateful<Div>,
        entity: gpui::Entity<Self>,
    ) -> crate::a11y_producer::Produced<Stateful<Div>> {
        let a11y = self.a11y.clone();
        let read_only = self.read_only;
        let disabled = self.disabled;
        crate::a11y_producer::produce(area, move |id, node, _, cx| {
            if read_only {
                node.set_read_only();
            }
            if disabled {
                node.set_disabled();
            }
            if let Some((mut nodes, selection)) = a11y
                .borrow_mut()
                .nodes(|key| crate::a11y_producer::synthetic(id, key))
            {
                if let Some(selection) = selection {
                    node.set_text_selection(selection);
                }
                node.set_children(nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                nodes.extend(entity.read(cx).completion.accessibility(id, node));
                nodes
            } else {
                entity.read(cx).completion.accessibility(id, node)
            }
        })
        .with_explicit_child_order()
    }
}

impl TextArea {
    /// Adds suggestions at a provider-defined trigger, keeping focus in the field.
    pub fn completions(mut self, provider: Rc<dyn crate::CompletionProvider>) -> Self {
        self.completion.provider = Some(provider);
        self
    }
    /// Replaces or removes the provider and closes its current list.
    pub fn set_completions(
        &mut self,
        provider: Option<Rc<dyn crate::CompletionProvider>>,
        cx: &mut Context<Self>,
    ) {
        self.completion.reset(cx);
        self.completion.provider = provider;
        completion::State::subscribe(self, cx);
        completion::State::sync(self, false, cx);
        cx.notify();
    }
}
impl completion::Host for TextArea {
    fn completion(&mut self) -> &mut completion::State {
        &mut self.completion
    }
    fn completion_state(&self) -> &completion::State {
        &self.completion
    }
    fn completion_editing(&self) -> &Editing {
        &self.editing
    }
    fn completion_fallback(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "enter" => self.newline(&Newline, window, cx),
            "up" => self.go(Motion::Up, false, window, cx),
            "down" => self.go(Motion::Down, false, window, cx),
            _ => cx.propagate(),
        }
    }
    fn completion_enabled(&self) -> bool {
        self.focused && !self.disabled && !self.read_only
    }
    fn completion_insert(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only || self.disabled {
            return false;
        }
        self.edit(
            "completion",
            Some(range),
            &normalize(text),
            Edit::Other,
            window,
            cx,
        );
        true
    }
}

#[cfg(test)]
mod tests;
