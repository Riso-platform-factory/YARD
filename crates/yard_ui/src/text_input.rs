//! A single-line text input.
//!
//! Adapted from `crates/gpui/examples/input.rs` of Zed at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed Apache-2.0. That example
//! supplies the input handler and painting; editing and undo are ported from crew_ui.

pub(crate) mod blink;
pub(crate) mod completion;
pub(crate) mod context_menu;
pub(crate) mod editing;
pub use completion::{
    CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, StaticCompletions,
};
mod failure;
mod number_keys;
pub use number_keys::bind_number_field_keys;
pub(crate) use number_keys::{
    NumberDecrease, NumberIncrease, NumberLargeDecrease, NumberLargeIncrease,
};

use crate::editor_spellcheck::EditorSpellcheck;
use crate::text::{CARET_WIDTH, editor_text};
use blink::{Blink, has_focus};
use editing::{
    Deletion,
    Direction::{Backward, Forward},
    Edit, Editing,
    LineMode::SingleLine,
};
use failure::Failure;
use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, Font, GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, SharedString,
    Style, Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, WeakFocusHandle,
    Window, WrappedLine,
    accesskit::{ActionData, Invalid, Node},
    div, fill, point,
    prelude::*,
    px, relative, size,
};
use std::{borrow::Cow, cell::RefCell, ops::Range, rc::Rc, sync::Arc};
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

const KEY_CONTEXT: &str = "TextInput";
const BULLET: &str = "•";

pub(crate) fn selection_has_focus(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    if !window.is_window_active() {
        return false;
    }
    if focus.contains_focused(window, cx) {
        return true;
    }
    // Keyboard menus in rich text can originate at a link inside the document.
    let origin =
        crate::window_overlay_origin(window, cx).filter(|origin| focus.contains(origin, window));
    context_menu::focused_menu(origin.as_ref().unwrap_or(focus), window, cx).is_some()
}

pub(crate) fn selection_color(has_focus: bool, cx: &App) -> Hsla {
    let color = cx.theme().players().local().selection;
    if has_focus || crate::forced_colors_active(cx) {
        color
    } else {
        color.opacity(0.5)
    }
}

mod actions {
    use gpui::actions;
    actions!(
        text_input,
        [
            Backspace,
            Delete,
            DeleteWordBackward,
            DeleteWordForward,
            DeleteToLineStart,
            DeleteToLineEnd,
            Left,
            Right,
            WordLeft,
            WordRight,
            LineStart,
            LineEnd,
            SelectLeft,
            SelectRight,
            SelectWordLeft,
            SelectWordRight,
            SelectLineStart,
            SelectLineEnd,
            SelectAll,
            Copy,
            Cut,
            Paste,
            Enter,
        ]
    );
}
use actions::*;
pub use actions::{Copy, Cut, Paste, SelectAll};
pub use history_actions::{Redo, Undo};

// The shell re-exports these commands. They live here so the text controls
// can handle them without depending on the shell.
#[doc(hidden)]
pub mod history_actions {
    #[derive(Clone, PartialEq, Default, gpui::Action)]
    #[action(namespace = yard, deprecated_aliases = ["text_input::Undo", "text_area::Undo"])]
    pub struct Undo;

    #[derive(Clone, PartialEq, Default, gpui::Action)]
    #[action(namespace = yard, deprecated_aliases = ["text_input::Redo", "text_area::Redo"])]
    pub struct Redo;
}

#[derive(Default)]
struct TextHistoryTargets(Rc<RefCell<Vec<WeakFocusHandle>>>);

impl gpui::Global for TextHistoryTargets {}

pub(crate) fn track_text_history_target(focus: &FocusHandle, cx: &mut App) -> Subscription {
    let targets = cx.default_global::<TextHistoryTargets>().0.clone();
    let focus = focus.downgrade();
    targets.borrow_mut().push(focus.clone());
    Subscription::new(move || targets.borrow_mut().retain(|target| target != &focus))
}

/// Reports whether the focus belongs to a text history, even with no available edit.
#[doc(hidden)]
pub fn is_text_history_target(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    cx.try_global::<TextHistoryTargets>()
        .is_some_and(|targets| {
            targets.0.borrow().iter().any(|target| {
                target == focus
                    || target
                        .upgrade()
                        .is_some_and(|target| target.contains(focus, window))
            })
        })
}

/// Binds the platform's single-line editing keys.
pub fn bind_text_input_keys(cx: &mut App) {
    completion::bind_keys(cx);
    let mut bindings: Vec<(&str, Box<dyn gpui::Action>)> = vec![
        ("shift-backspace", Box::new(Backspace)),
        ("backspace", Box::new(Backspace)),
        ("delete", Box::new(Delete)),
        ("left", Box::new(Left)),
        ("right", Box::new(Right)),
        ("home", Box::new(LineStart)),
        ("end", Box::new(LineEnd)),
        ("shift-left", Box::new(SelectLeft)),
        ("shift-right", Box::new(SelectRight)),
        ("shift-home", Box::new(SelectLineStart)),
        ("shift-end", Box::new(SelectLineEnd)),
        ("enter", Box::new(Enter)),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend::<[(&str, Box<dyn gpui::Action>); _]>([
        ("alt-backspace", Box::new(DeleteWordBackward)),
        ("alt-delete", Box::new(DeleteWordForward)),
        ("cmd-backspace", Box::new(DeleteToLineStart)),
        ("cmd-delete", Box::new(DeleteToLineEnd)),
        ("ctrl-k", Box::new(DeleteToLineEnd)),
        ("ctrl-h", Box::new(Backspace)),
        ("ctrl-d", Box::new(Delete)),
        ("ctrl-b", Box::new(Left)),
        ("ctrl-f", Box::new(Right)),
        ("alt-left", Box::new(WordLeft)),
        ("alt-right", Box::new(WordRight)),
        ("cmd-left", Box::new(LineStart)),
        ("cmd-right", Box::new(LineEnd)),
        ("ctrl-a", Box::new(LineStart)),
        ("ctrl-e", Box::new(LineEnd)),
        ("ctrl-shift-b", Box::new(SelectLeft)),
        ("ctrl-shift-f", Box::new(SelectRight)),
        ("alt-shift-left", Box::new(SelectWordLeft)),
        ("alt-shift-right", Box::new(SelectWordRight)),
        ("cmd-shift-left", Box::new(SelectLineStart)),
        ("cmd-shift-right", Box::new(SelectLineEnd)),
        ("ctrl-shift-a", Box::new(SelectLineStart)),
        ("ctrl-shift-e", Box::new(SelectLineEnd)),
        ("cmd-a", Box::new(SelectAll)),
        ("cmd-c", Box::new(Copy)),
        ("cmd-x", Box::new(Cut)),
        ("cmd-v", Box::new(Paste)),
        ("cmd-z", Box::new(Undo)),
        ("cmd-shift-z", Box::new(Redo)),
    ]);
    #[cfg(not(target_os = "macos"))]
    bindings.extend::<[(&str, Box<dyn gpui::Action>); _]>([
        ("ctrl-backspace", Box::new(DeleteWordBackward)),
        ("ctrl-delete", Box::new(DeleteWordForward)),
        ("ctrl-left", Box::new(WordLeft)),
        ("ctrl-right", Box::new(WordRight)),
        ("ctrl-shift-left", Box::new(SelectWordLeft)),
        ("ctrl-shift-right", Box::new(SelectWordRight)),
        ("ctrl-a", Box::new(SelectAll)),
        ("ctrl-insert", Box::new(Copy)),
        ("shift-delete", Box::new(Cut)),
        ("shift-insert", Box::new(Paste)),
        ("ctrl-c", Box::new(Copy)),
        ("ctrl-x", Box::new(Cut)),
        ("ctrl-v", Box::new(Paste)),
        ("ctrl-z", Box::new(Undo)),
        ("ctrl-shift-z", Box::new(Redo)),
        ("ctrl-y", Box::new(Redo)),
    ]);
    let _group = tracing::info_span!("text-input-keys", count = bindings.len()).entered();
    let mut specs = Vec::with_capacity(bindings.len());
    for (keys, action) in bindings {
        tracing::debug!(keys, action = action.name(), "binding text input key");
        let context = if action.as_any().is::<Undo>() || action.as_any().is::<Redo>() {
            "TextInput && !Shell"
        } else {
            KEY_CONTEXT
        };
        specs.push(yard_keymap::BindingSpec::new(
            keys,
            action,
            Some(context),
            yard_keymap::BindingSource::Ui,
        ));
    }
    yard_keymap::register_bindings(cx, specs);
}

/// What a [`TextInput`] tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The text changed.
    Changed,
    /// The user pressed Enter. The text is not cleared.
    Confirmed,
}

#[derive(Clone, Copy)]
enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
}

/// The shaped single line, retained for hit testing and input methods.
struct Layout {
    lines: Vec<WrappedLine>,
    spelling_glyphs: Option<Rc<[PositionedGlyph]>>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
    display_len: usize,
    // The source byte boundary represented by each bullet, including the end.
    mask_offsets: Option<Vec<usize>>,
}
impl Layout {
    fn display_offset(&self, offset: usize) -> usize {
        self.mask_offsets.as_ref().map_or(offset, |offsets| {
            offsets
                .partition_point(|boundary| *boundary <= offset)
                .saturating_sub(1)
                * BULLET.len()
        })
    }

    fn source_offset(&self, offset: usize) -> usize {
        self.mask_offsets
            .as_ref()
            .map_or(offset, |offsets| offsets[offset / BULLET.len()])
    }

    fn position(&self, offset: usize) -> Point<Pixels> {
        self.lines
            .first()
            .and_then(|line| {
                line.position_for_index(
                    self.display_offset(offset).min(self.display_len),
                    self.line_height,
                )
            })
            .unwrap_or_default()
    }
    fn offset(&self, position: Point<Pixels>) -> usize {
        self.lines.first().map_or(0, |line| {
            let index = match line.closest_index_for_position(
                point(position.x.max(Pixels::ZERO), Pixels::ZERO),
                self.line_height,
            ) {
                Ok(index) | Err(index) => index,
            };
            self.source_offset(index.min(self.display_len))
        })
    }
}

pub(crate) struct PositionedGlyph {
    pub(crate) bytes: Range<usize>,
    pub(crate) x: Pixels,
}

/// GPUI gives glyphs in visual order. Recover cluster ends from the same
/// starts in logical order, since an RTL cluster's next glyph can precede it.
pub(crate) fn glyph_starts(glyphs: &[(usize, Pixels)]) -> Vec<usize> {
    let mut starts: Vec<_> = glyphs.iter().map(|&(index, _)| index).collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

pub(crate) fn cluster_end(starts: &[usize], index: usize, len: usize) -> usize {
    let next = starts.partition_point(|start| *start <= index);
    starts.get(next).copied().unwrap_or(len)
}

pub(crate) fn glyph_cells(
    glyphs: &[PositionedGlyph],
    right: Pixels,
) -> impl Iterator<Item = (&Range<usize>, Range<Pixels>)> {
    let mut clusters = glyphs.chunk_by(|a, b| a.bytes == b.bytes).peekable();
    std::iter::from_fn(move || {
        let start = &clusters.next()?[0];
        let end = clusters.peek().map_or(right, |cluster| cluster[0].x);
        Some((&start.bytes, start.x..end))
    })
}

pub(crate) fn visible_glyph_ranges(
    glyphs: &[PositionedGlyph],
    width: Pixels,
    clip: Range<Pixels>,
    ranges: &mut Vec<Range<usize>>,
) {
    for (bytes, cell) in glyph_cells(glyphs, width) {
        if bytes.is_empty() || cell.is_empty() || cell.start >= clip.end || cell.end <= clip.start {
            continue;
        }
        if let Some(previous) = ranges.last_mut()
            && bytes.start <= previous.end
            && previous.start <= bytes.end
        {
            previous.start = previous.start.min(bytes.start);
            previous.end = previous.end.max(bytes.end);
        } else {
            ranges.push(bytes.clone());
        }
    }
}

pub(crate) fn glyph_underlines(
    glyphs: &[PositionedGlyph],
    width: Pixels,
    range: Range<usize>,
    origin: Point<Pixels>,
) -> impl Iterator<Item = (Point<Pixels>, Pixels)> + '_ {
    let mut cells = glyph_cells(glyphs, width)
        .filter(|(_, cell)| !cell.is_empty())
        .peekable();
    let matches = move |bytes: &Range<usize>| bytes.start < range.end && range.start < bytes.end;
    std::iter::from_fn(move || {
        let (_, mut span) = cells.find(|(bytes, _)| matches(bytes))?;
        while let Some((_, next)) =
            cells.next_if(|(bytes, cell)| matches(bytes) && span.end == cell.start)
        {
            span.end = next.end;
        }
        Some((
            origin + point(span.start, Pixels::ZERO),
            span.end - span.start,
        ))
    })
}

type NumericAction = Rc<dyn Fn(AccessibleAction, Option<&ActionData>, &mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct NumericAccessibility {
    pub(crate) value: f64,
    pub(crate) bounds: Option<(f64, f64)>,
    pub(crate) step: f64,
    pub(crate) jump: f64,
    pub(crate) action: NumericAction,
}

impl NumericAccessibility {
    pub(crate) fn write(&self, node: &mut Node) {
        node.set_numeric_value(self.value);
        if let Some((min, max)) = self.bounds {
            node.set_min_numeric_value(min);
            node.set_max_numeric_value(max);
        }
        node.set_numeric_value_step(self.step);
        node.set_numeric_value_jump(self.jump);
    }
}

/// A borderless single-line input with selection, clipboard, undo and IME composition.
pub struct TextInput {
    completion: completion::State,
    accessible_listbox: crate::ListBoxState,
    accessible_status: Option<SharedString>,
    accessible_snapshot: Rc<RefCell<Option<gpui::accesskit::TreeUpdate>>>,
    pub(crate) spelling: EditorSpellcheck,
    focus: FocusHandle,
    pub(crate) menu: crate::text_input::context_menu::Options,
    editing: Editing,
    label: Option<SharedString>,
    placeholder: SharedString,
    description: Option<SharedString>,
    invalid: bool,
    numeric: bool,
    numeric_accessibility: Option<NumericAccessibility>,
    disabled: bool,
    read_only: bool,
    masked: bool,
    max_length: Option<usize>,
    limit_scanned: usize,
    layout: Option<Rc<Layout>>,
    scroll: Pixels,
    selecting: bool,
    focused: bool,
    blink: Blink,
    show_focus_ring: bool,
    failed: Failure,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    /// Links this input to the selected option published by a listbox.
    pub fn set_accessible_listbox(&mut self, listbox: crate::ListBoxState) {
        self.accessible_listbox = listbox;
    }

    /// Sets a stable polite status for this control's result set.
    pub fn set_accessible_status(&mut self, status: Option<SharedString>) {
        self.accessible_status = status;
    }

    /// Snapshot of the payload consumed by the production publishing callback.
    pub fn accessible_nodes(&self) -> Option<gpui::accesskit::TreeUpdate> {
        self.accessible_snapshot.borrow().clone()
    }

    /// Dispatches the production accessibility editing handler.
    #[doc(hidden)]
    pub fn perform_a11y_action(
        &mut self,
        action: AccessibleAction,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editable() {
            return false;
        }
        match (action, data) {
            (AccessibleAction::SetValue, Some(ActionData::Value(value))) => {
                self.set_value_from_assistive_technology(value.to_string(), window, cx);
            }
            (AccessibleAction::ReplaceSelectedText, Some(ActionData::Value(value))) => {
                let Some(value) = SingleLine.normalize(&value, None).into_edit() else {
                    return true;
                };
                let range = self.editing.replacement_range(None);
                if let Some(text) = self.limit_input(&range, &value, true, cx) {
                    self.edit(range, text, Edit::Other, window, cx);
                }
            }
            (AccessibleAction::SetTextSelection, Some(ActionData::SetTextSelection(selection))) => {
                let snapshot = self.accessible_snapshot.borrow();
                let Some(tree) = snapshot.as_ref() else {
                    return false;
                };
                let Some((id, _)) = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == Role::TextRun)
                else {
                    return false;
                };
                if selection.anchor.node != *id || selection.focus.node != *id {
                    return false;
                }
                let (_, boundaries) = crate::text_area::runs::single_line_boundaries(
                    self.editing.committed_text(),
                    self.masked,
                );
                let (Some(&anchor), Some(&focus)) = (
                    boundaries.get(selection.anchor.character_index),
                    boundaries.get(selection.focus.character_index),
                ) else {
                    return false;
                };
                drop(snapshot);
                let select = |editing: &mut Editing| {
                    editing.move_to(anchor);
                    editing.select_to(focus);
                };
                if self.editing.marked().is_some() {
                    let changed = self.editing.cancel_composition();
                    self.layout = None;
                    select(&mut self.editing);
                    self.edited(changed, false, window, cx);
                } else {
                    self.change_selection(window, cx, select);
                }
            }
            _ => return false,
        }
        true
    }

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
                        // Fails only when the view or window has gone.
                        view.update(cx, |_, cx| cx.notify()).ok();
                    });
                    this.completion.close("blur", cx);
                }
                this.focused = false;
                this.blink.stop();
                this.selecting = false;
                cx.notify();
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !this.disabled && has_focus(&this.focus, window) {
                    this.blink.restart(cx, |field| &mut field.blink);
                    cx.notify();
                } else {
                    this.blink.stop();
                }
            }),
        ];
        Self {
            completion: completion::State::new(window.window_handle().window_id()),
            accessible_listbox: crate::ListBoxState::default(),
            accessible_status: None,
            accessible_snapshot: Rc::default(),
            focus,
            menu: Default::default(),
            editing: Editing::new(),
            label: None,
            placeholder: SharedString::default(),
            description: None,
            invalid: false,
            spelling: EditorSpellcheck::default(),
            numeric: false,
            numeric_accessibility: None,
            disabled: false,
            read_only: false,
            masked: false,
            max_length: None,
            limit_scanned: 0,
            layout: None,
            scroll: Pixels::ZERO,
            selecting: false,
            focused: false,
            blink: Blink::default(),
            show_focus_ring: true,
            failed: Failure::default(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }

    pub(crate) fn with_menu(mut self, menu: crate::text_input::context_menu::Options) -> Self {
        self.menu = menu;
        self
    }

    pub(crate) fn show_focus_ring(mut self, show: bool) -> Self {
        self.show_focus_ring = show;
        self
    }

    /// Sets the name announced by assistive technology.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Updates the name announced by assistive technology without changing the input value.
    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_field_label(Some(label.into()), cx);
    }

    pub(crate) fn set_field_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        if self.label == label {
            return;
        }
        self.label = label;
        cx.notify();
    }

    /// Updates the placeholder without changing the input value.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = text.into();
        cx.notify();
    }

    fn accessible_name(&self) -> SharedString {
        self.label
            .clone()
            .unwrap_or_else(|| self.placeholder.clone())
    }

    /// The text shown, muted, while the input is empty.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Disables user input and removes this editor from tab traversal.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.apply_disabled(disabled);
        self
    }

    fn apply_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
        self.focus = self.focus.clone().tab_stop(!disabled);
        if disabled {
            self.selecting = false;
            self.blink.stop();
        }
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.apply_disabled(disabled);
        if disabled {
            self.cancel_composition(cx);
            self.completion.close("blur", cx);
        } else if self.focused {
            self.blink.restart(cx, |input| &mut input.blink);
        }
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        cx.notify();
    }

    /// Allows selection and copying while refusing user edits.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only == read_only {
            return;
        }
        if read_only {
            self.cancel_composition(cx);
        }
        self.read_only = read_only;
        if read_only {
            self.completion.close("read-only", cx);
        }
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        cx.notify();
    }

    fn cancel_composition(&mut self, cx: &mut Context<Self>) {
        if self.editing.cancel_composition() {
            self.layout = None;
            self.spelling.changed(cx);
            self.show_cursor(false, cx);
            self.changed(cx);
        }
    }

    /// Draws a bullet per grapheme and prevents copying the value.
    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked == masked {
            return;
        }
        if masked {
            self.cancel_composition(cx);
        }
        self.masked = masked;
        if masked {
            self.completion.close("blur", cx);
        }
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        self.layout = None;
        self.scroll = Pixels::ZERO;
        cx.notify();
    }

    /// Limits user edits to this many graphemes.
    pub fn max_length(mut self, max_length: usize) -> Self {
        self.max_length = Some(max_length);
        self
    }

    pub fn set_max_length(&mut self, limit: Option<usize>, cx: &mut Context<Self>) {
        self.max_length = limit;
        cx.notify();
    }

    pub fn set_field_accessibility(
        &mut self,
        description: Option<SharedString>,
        invalid: bool,
        cx: &mut Context<Self>,
    ) {
        if self.description == description && self.invalid == invalid {
            return;
        }
        self.description = description;
        self.invalid = invalid;
        cx.notify();
    }

    pub(crate) fn set_numeric_accessibility(
        &mut self,
        numeric: NumericAccessibility,
        cx: &mut Context<Self>,
    ) {
        self.numeric_accessibility = Some(numeric);
        cx.notify();
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub(crate) fn spelling_eligible(&self) -> bool {
        self.editable() && !self.masked && !self.numeric
    }

    fn editable(&self) -> bool {
        !self.disabled && !self.read_only
    }

    fn a11y_role(&self) -> Role {
        if self.numeric_accessibility.is_some() {
            Role::SpinButton
        } else if self.masked {
            Role::PasswordInput
        } else {
            Role::TextInput
        }
    }

    fn accessible_value(&self) -> SharedString {
        if self.masked {
            BULLET
                .repeat(self.editing.committed_text().graphemes(true).count())
                .into()
        } else {
            self.editing.committed_text().to_owned().into()
        }
    }

    fn a11y_flags(&self) -> impl FnOnce(&mut Node) + use<> {
        let (invalid, disabled, read_only) = (self.invalid, self.disabled, self.read_only);
        let numeric = self.numeric_accessibility.clone();
        move |node| {
            if let Some(numeric) = numeric {
                numeric.write(node);
            }
            if invalid {
                node.set_invalid(Invalid::True);
            }
            if disabled {
                node.set_disabled();
                node.remove_action(AccessibleAction::Focus);
            }
            if read_only {
                node.set_read_only();
            }
        }
    }

    #[doc(hidden)]
    pub fn a11y_node(&self) -> Node {
        let mut node = Node::new(self.a11y_role());
        let name = self.accessible_name();
        if !name.is_empty() {
            node.set_label(name.to_string());
        }
        if !self.placeholder.is_empty() {
            node.set_placeholder(self.placeholder.to_string());
        }
        node.set_value(self.accessible_value().to_string());
        if let Some(description) = &self.description {
            node.set_description(description.to_string());
        }
        node.add_action(AccessibleAction::Focus);
        if self.editable() {
            node.add_action(AccessibleAction::SetValue);
            node.add_action(AccessibleAction::SetTextSelection);
            node.add_action(AccessibleAction::ReplaceSelectedText);
            if self.numeric_accessibility.is_some() {
                node.add_action(AccessibleAction::Increment);
                node.add_action(AccessibleAction::Decrement);
            }
        }
        self.a11y_flags()(&mut node);
        node
    }

    pub fn text(&self) -> &str {
        self.editing.text()
    }

    /// Replaces the text and forgets the undo history.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.completion.reset(cx);
        let text = SingleLine.normalize(&text.into(), None).text;
        let changed = self.text() != text;
        self.editing.set_text(text);
        self.spelling.changed(cx);
        self.scroll = Pixels::ZERO;
        self.show_cursor(false, cx);
        if changed {
            self.changed(cx);
        }
    }

    /// Replaces the value as an edit and moves the caret to the end.
    #[doc(hidden)]
    pub fn set_value_from_assistive_technology(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() {
            return;
        }
        let _group = tracing::info_span!("text-input-set-value", length = value.len()).entered();
        let value = SingleLine.normalize(&value, None).text;
        let range = 0..self.text().len();
        let value = self
            .limit_input(&range, &value, true, cx)
            .unwrap_or_default();
        if value == self.text() {
            return;
        }

        self.edit(range, value, Edit::Other, window, cx);
        tracing::debug!("set");
    }

    fn change_selection<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Editing) -> R,
    ) -> R {
        let (changed, result) = self.editing.change_selection(change);
        if changed {
            window.notify_text_selection_changed(&self.focus);
            self.selection_changed(false, window, cx);
        }
        result
    }

    fn selection_changed(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.invalidate_character_coordinates();
        self.show_cursor(allow, cx);
    }

    fn show_cursor(&mut self, allow: bool, cx: &mut Context<Self>) {
        completion::State::sync(self, allow, cx);
        if self.focused && !self.disabled {
            self.blink.restart(cx, |field| &mut field.blink);
        }
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.failed.changed();
        tracing::trace!(length = self.text().len(), "text changed");
        cx.emit(TextInputEvent::Changed);
    }

    fn edited(&mut self, changed: bool, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.spelling.changed(cx);
        window.notify_text_input_changed(&self.focus);
        self.selection_changed(allow, window, cx);
        if changed {
            self.changed(cx);
        }
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_empty_edit(&range, text) {
            return;
        }
        if self.completion.provider.is_some() {
            self.completion.whitespace_input = text.chars().any(char::is_whitespace);
        }
        let changed = self.editing.replace(Some(range), text, edit);
        self.edited(changed, edit.opens_completion(), window, cx);
    }

    /// Cumulative character visits made by the completion scan.
    #[doc(hidden)]
    pub fn completion_chars_scanned(&self) -> usize {
        self.completion.chars_scanned
    }

    #[doc(hidden)]
    pub fn limit_grapheme_bytes_scanned(&self) -> usize {
        self.limit_scanned
    }

    fn limit_input<'a>(
        &mut self,
        range: &Range<usize>,
        insertion: &'a str,
        truncate: bool,
        cx: &Context<Self>,
    ) -> Option<&'a str> {
        let Some(limit) = self.max_length else {
            return Some(insertion);
        };
        if insertion.is_empty() {
            return Some(insertion);
        }
        let (kept, scanned) = self.measure_limited_input(range, insertion, truncate, limit);
        self.limit_scanned = self.limit_scanned.saturating_add(scanned);
        if kept == insertion.len() {
            return Some(insertion);
        }
        let _span = tracing::debug_span!("text-field-limit", id = ?cx.entity_id()).entered();
        tracing::debug!(before = insertion.len(), after = kept, "limited text input");
        truncate.then_some(&insertion[..kept])
    }

    fn measure_limited_input(
        &self,
        range: &Range<usize>,
        insertion: &str,
        truncate: bool,
        limit: usize,
    ) -> (usize, usize) {
        let value = self.editing.text();
        let (prefix, suffix) = (&value[..range.start], &value[range.end..]);
        let outside = prefix.graphemes(true).count() + suffix.graphemes(true).count();
        let mut scanned = prefix.len() + suffix.len() + insertion.len();
        // At each join, contextual rules can merge the leading combining
        // cluster and the next pictograph or consonant into the preceding one.
        // Allow these two possible merges per edge, then verify real counts.
        const JOIN_ALLOWANCE: usize = 4;
        let upper = limit.saturating_add(JOIN_ALLOWANCE).saturating_sub(outside);
        let end = insertion
            .grapheme_indices(true)
            .nth(upper)
            .map_or(insertion.len(), |(offset, _)| offset);

        let mut kept = 0;
        if end > 0 && (truncate || end == insertion.len()) {
            let mut candidate = String::with_capacity(prefix.len() + end + suffix.len());
            candidate.push_str(prefix);
            let cuts = std::iter::once(end).chain(
                insertion[..end]
                    .grapheme_indices(true)
                    .rev()
                    .map(|(offset, _)| offset),
            );
            let attempts = if truncate { JOIN_ALLOWANCE + 1 } else { 1 };
            for (attempt, cut) in cuts.take(attempts).enumerate() {
                if attempt > 0 {
                    // Include any context inspected when stepping back a boundary.
                    scanned += end;
                }
                if cut == 0 {
                    break;
                }
                candidate.truncate(prefix.len());
                candidate.push_str(&insertion[..cut]);
                candidate.push_str(suffix);
                scanned += candidate.len();
                if candidate
                    .graphemes(true)
                    .take(limit.saturating_add(1))
                    .count()
                    <= limit
                {
                    kept = cut;
                    break;
                }
            }
        }
        (kept, scanned)
    }

    fn target(&mut self, motion: Motion) -> usize {
        let cursor = self.editing.cursor();
        match motion {
            Motion::Left => self.editing.previous_grapheme(cursor),
            Motion::Right => self.editing.next_grapheme(cursor),
            Motion::WordLeft if self.masked => 0,
            Motion::WordRight if self.masked => self.text().len(),
            Motion::WordLeft => self.editing.previous_word(cursor),
            Motion::WordRight => self.editing.next_word(cursor),
            Motion::LineStart => 0,
            Motion::LineEnd => self.text().len(),
        }
    }

    fn go(&mut self, motion: Motion, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let selection = self.editing.selection();
        let target =
            if !select && !selection.is_empty() && matches!(motion, Motion::Left | Motion::Right) {
                // Leaving a selection sideways lands on its edge.
                if matches!(motion, Motion::Left) {
                    selection.start
                } else {
                    selection.end
                }
            } else {
                self.target(motion)
            };
        self.change_selection(window, cx, |editing| {
            if select {
                editing.select_to(target);
            } else {
                editing.move_to(target);
            }
        });
    }

    fn delete(&mut self, what: Deletion, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || self.editing.marked().is_some() {
            return;
        }
        let what = match what {
            Deletion::Word(direction) if self.masked => Deletion::TextEdge(direction),
            _ => what,
        };
        if let Some((range, edit)) = self.editing.deletion(what) {
            self.edit(range, "", edit, window, cx);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.editing.selection();
        if self.disabled || self.masked || selection.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.editing.text()[selection].to_owned(),
        ));
        true
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || !self.copy(cx) {
            return;
        }
        let selection = self.editing.selection();
        tracing::debug!(length = selection.len(), "cut");
        let needs_limit = self.editing.marked().is_some()
            && self.max_length.is_some_and(|limit| {
                let text = self.text();
                let too_long = |value: &str| value.graphemes(true).nth(limit).is_some();
                if too_long(text) {
                    return true;
                }
                // Removing part of a grapheme can split it into several.
                let mut remaining = String::with_capacity(text.len() - selection.len());
                remaining.push_str(&text[..selection.start]);
                remaining.push_str(&text[selection.end..]);
                too_long(&remaining)
            });
        if needs_limit {
            // Keep the oversized preedit out of the undo history.
            self.editing.delete_from_composition(selection);
            if !self.commit_composition(Edit::Other, window, cx) {
                self.edited(true, false, window, cx);
            }
        } else {
            self.editing.unmark();
            self.edit(selection, "", Edit::Other, window, cx);
        }
    }

    /// Settles the preedit and reports whether truncation emitted a change.
    fn commit_composition(
        &mut self,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(marked) = self.editing.marked() {
            let text = self.text()[marked.clone()].to_owned();
            let limited = self
                .limit_input(&marked, &text, true, cx)
                .unwrap_or_default();
            if text.len() != limited.len() {
                self.edit(marked, limited, edit, window, cx);
                return true;
            }
        }
        self.editing.unmark();
        false
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.editing.marked().is_some() {
            return;
        }
        tracing::debug!(length = self.text().len(), "text confirmed");
        cx.emit(TextInputEvent::Confirmed);
    }

    /// The offset under a point in the window.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else {
            return 0;
        };
        self.editing.grapheme_boundary(layout.offset(point(
            position.x - layout.bounds.left() + self.scroll,
            Pixels::ZERO,
        )))
    }

    pub(crate) fn prepare_padding_menu(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::text_input::context_menu::PreparedMenu> {
        self.prepare_menu_at(position, true, window, cx)
    }

    fn history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let changed = if undo {
            self.editing.undo()
        } else {
            self.editing.redo()
        };
        if changed {
            self.edited(true, false, window, cx);
        }
    }

    pub(crate) fn prepare_menu(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::text_input::context_menu::PreparedMenu> {
        self.prepare_menu_at(position, false, window, cx)
    }

    fn prepare_menu_at(
        &mut self,
        position: Option<Point<Pixels>>,
        field_padding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::text_input::context_menu::PreparedMenu> {
        if self.disabled {
            return None;
        }
        if let Some(position) = position {
            let selection = self.editing.selection();
            let inside = self.layout.as_ref().is_some_and(|layout| {
                if selection.is_empty() {
                    return false;
                }
                let start = layout.position(selection.start).x;
                let end = layout.position(selection.end).x;
                let x = position.x - layout.bounds.left() + self.scroll;
                layout.bounds.contains(&position)
                    && position.y < layout.bounds.top() + layout.line_height
                    && (start.min(end)..start.max(end)).contains(&x)
            });
            if !inside {
                let offset = match self.layout.as_ref().filter(|_| field_padding) {
                    Some(layout) if position.x < layout.bounds.left() => 0,
                    Some(layout) if position.x >= layout.bounds.right() => self.text().len(),
                    _ => self.offset_at(position),
                };
                self.change_selection(window, cx, |editing| editing.move_to(offset));
            }
        }
        window.focus(&self.focus, cx);
        let spelling = self.spelling.menu(
            |range| match position {
                Some(position) => self
                    .layout
                    .as_ref()
                    .filter(|layout| {
                        layout.bounds.contains(&position)
                            && position.y < layout.bounds.top() + layout.line_height
                    })
                    .is_some_and(|layout| {
                        let (Some(glyphs), Some(line)) =
                            (&layout.spelling_glyphs, layout.lines.first())
                        else {
                            return false;
                        };
                        let origin = point(layout.bounds.left() - self.scroll, layout.bounds.top());
                        glyph_underlines(glyphs, line.unwrapped_layout.width, range.clone(), origin)
                            .any(|(start, width)| (start.x..start.x + width).contains(&position.x))
                    }),
                None => (range.start..=range.end).contains(&self.editing.cursor()),
            },
            Some(Self::spelling_suggestion_fits),
            Self::replace_spelling,
            cx,
        );
        Some(crate::text_input::context_menu::PreparedMenu {
            focus: self.focus.clone(),
            enabled: self.editing.menu_items(self.editable(), self.masked),
            anchor: self.layout.as_ref().map(|layout| {
                let cursor = layout.position(self.editing.cursor());
                Bounds::new(
                    point(
                        layout.bounds.left() + cursor.x - self.scroll,
                        layout.bounds.top(),
                    ),
                    size(CARET_WIDTH, layout.line_height),
                )
            }),
            spelling,
        })
    }

    fn spelling_suggestion_fits(&self, range: &Range<usize>, suggestion: &str) -> bool {
        self.max_length.is_none_or(|limit| {
            let text = SingleLine.normalize(suggestion, None).text;
            self.measure_limited_input(range, &text, false, limit).0 == text.len()
        })
    }

    fn replace_spelling(
        &mut self,
        range: Range<usize>,
        suggestion: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.spelling_eligible() || self.editing.marked().is_some() {
            return;
        }
        let Some(text) = SingleLine.normalize(suggestion, None).into_edit() else {
            return;
        };
        if let Some(text) = self.limit_input(&range, &text, false, cx) {
            self.edit(range, text, Edit::Other, window, cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.menu.control_click(event, cx) {
            return;
        }
        window.focus(&self.focus, cx);
        self.selecting = true;
        let offset = self.offset_at(event.position);
        let masked = self.masked;
        self.change_selection(window, cx, |editing| {
            if event.modifiers.shift {
                editing.select_to(offset);
                return;
            }
            let (selection, text) = editing.pointer_selection();
            selection.begin(
                offset,
                event.click_count,
                || {
                    if masked {
                        0..text.len()
                    } else {
                        text.word_at(offset)
                    }
                },
                || 0..text.len(),
            );
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        if !self.disabled && self.selecting {
            let offset = self.offset_at(event.position);
            let masked = self.masked;
            self.change_selection(window, cx, |editing| {
                let (selection, text) = editing.pointer_selection();
                selection.extend(
                    offset,
                    || {
                        if masked {
                            0..text.len()
                        } else {
                            text.word_at(offset)
                        }
                    },
                    || 0..text.len(),
                );
            });
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            *actual_range = None;
            return None;
        }
        let range = self.editing.range_from_utf16(&range_utf16);
        actual_range.replace(self.editing.range_to_utf16(&range));
        Some(self.editing.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.editing.range_to_utf16(&self.editing.selection()),
            reversed: self.editing.reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let range = self.editing.range_from_utf16(&range_utf16);
        self.change_selection(window, cx, |editing| editing.select(range));
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.editing.offset_to_utf16(self.editing.text().len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.editing
            .marked()
            .map(|range| self.editing.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        if self.editing.marked().is_some() && !self.commit_composition(Edit::Input, window, cx) {
            self.edited(false, true, window, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() {
            return;
        }
        self.focused = has_focus(&self.focus, window);
        let composing = self.editing.marked().is_some();
        let Some((text, edit)) =
            self.editing
                .input_edit(new_text, range_utf16.as_ref(), SingleLine)
        else {
            return;
        };
        let range = self
            .editing
            .replacement_range(range_utf16.map(|range| self.editing.range_from_utf16(&range)));
        let Some(text) = self.limit_input(&range, &text, composing, cx) else {
            return;
        };
        if edit.opens_completion()
            && (range.start == 0
                || self.text()[..range.start]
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
        self.edit(range, text, edit, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() || self.masked {
            return;
        }
        let replaced = self
            .editing
            .composition_range(range_utf16, |range| self.editing.range_from_utf16(range));
        self.completion.composition_replaces(&replaced);
        let input = SingleLine.normalize(new_text, new_selected_range_utf16);
        let changed = self.text()[replaced.clone()] != input.text;
        let selection_only = !changed && self.editing.marked().as_ref() == Some(&replaced);
        let compose = |editing: &mut Editing| {
            editing.compose_bytes(Some(replaced), &input.text, input.selected)
        };
        if selection_only {
            self.change_selection(window, cx, compose);
        } else {
            compose(&mut self.editing);
            self.edited(changed, false, window, cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // The IME places its candidate window at the start of the range.
        let layout = self.layout.as_ref()?;
        let range = self.editing.range_from_utf16(&range_utf16);
        let start = layout.position(range.start);
        let end = layout.position(range.end);
        // ui-rules: platform IME candidate anchor requires nonzero geometry
        let anchor_width = px(1.);
        let width = if end.y == start.y {
            (end.x - start.x).max(anchor_width)
        } else {
            anchor_width
        };
        Some(Bounds::new(
            point(bounds.left() + start.x - self.scroll, bounds.top()),
            size(width, layout.line_height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.editable()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(self.editing.offset_to_utf16(self.offset_at(point)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    layout: Rc<Layout>,
    /// The lines to paint: the text, or the placeholder while it is empty.
    painted: Option<Vec<WrappedLine>>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    scroll: Pixels,
}

struct TextStyleNow {
    font: Font,
    font_size: Pixels,
    line_height: Pixels,
}

fn shape(
    text: &str,
    marked: Option<Range<usize>>,
    selection: Option<(Range<usize>, Hsla)>,
    color: Hsla,
    style: &TextStyleNow,
    window: &Window,
    failed: &Failure,
) -> Vec<WrappedLine> {
    let run = |len: usize, underlined: bool| TextRun {
        len,
        font: style.font.clone(),
        color,
        background_color: None,
        underline: underlined.then_some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.), // ui-rules: 1 px IME underline
            wavy: false,
        }),
        strikethrough: None,
    };
    let runs = if let Some((selection, selected_color)) = selection {
        let mut boundaries = vec![0, text.len(), selection.start, selection.end];
        if let Some(marked) = &marked {
            boundaries.extend([marked.start, marked.end]);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        boundaries
            .windows(2)
            .map(|range| {
                let mut r = run(
                    range[1] - range[0],
                    marked.as_ref().is_some_and(|m| m.contains(&range[0])),
                );
                if selection.contains(&range[0]) {
                    r.color = selected_color;
                    if let Some(underline) = &mut r.underline {
                        underline.color = Some(selected_color);
                    }
                }
                r
            })
            .collect::<Vec<_>>()
    } else {
        match marked {
            Some(marked) => vec![
                run(marked.start, false),
                run(marked.len(), true),
                run(text.len() - marked.end, false),
            ],
            None => vec![run(text.len(), false)],
        }
    };
    window
        .text_system()
        .shape_text(SharedString::new(text), style.font_size, &runs, None, None)
        .map(|lines| lines.into_vec())
        .unwrap_or_else(|error| {
            failed.report("shape", error);
            Vec::new()
        })
}

impl Element for TextElement {
    type RequestLayoutState = TextStyleNow;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // The text style is only known here, not when the layout is measured.
        let text_style = window.text_style();
        let style = TextStyleNow {
            font: text_style.font(),
            font_size: text_style.font_size.to_pixels(window.rem_size()),
            line_height: window.line_height(),
        };
        let mut layout_style = Style::default();
        layout_style.size.width = relative(1.).into();
        layout_style.size.height = style.line_height.into();
        let id = window.request_layout(layout_style, [], cx);
        (id, style)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let colors = cx.theme().colors();
        let player = cx.theme().players().local();
        let input = self.input.read(cx);
        let text = input.editing.text();
        let mask_offsets = input.masked.then(|| {
            text.grapheme_indices(true)
                .map(|(offset, _)| offset)
                .chain(std::iter::once(text.len()))
                .collect::<Vec<_>>()
        });
        let display = mask_offsets
            .as_ref()
            .map_or(Cow::Borrowed(text), |offsets| {
                Cow::Owned(BULLET.repeat(offsets.len() - 1))
            });
        let marked = input.editing.marked().map(|range| {
            mask_offsets.as_ref().map_or(range.clone(), |offsets| {
                let start = offsets
                    .partition_point(|&offset| offset <= range.start)
                    .saturating_sub(1);
                let end = offsets.partition_point(|&offset| offset < range.end);
                start * BULLET.len()..end * BULLET.len()
            })
        });
        let forced_palette = crate::forced_colors::active_palette(cx);
        let lines = shape(
            &display,
            marked,
            forced_palette
                .filter(|_| !input.disabled)
                .map(|p| {
                    let selection = input.editing.selection();
                    let selection = mask_offsets.as_ref().map_or(selection.clone(), |offsets| {
                        let start = offsets
                            .partition_point(|&offset| offset <= selection.start)
                            .saturating_sub(1);
                        let end = offsets.partition_point(|&offset| offset < selection.end);
                        start * BULLET.len()..end * BULLET.len()
                    });
                    (selection, p.highlight_text.into())
                })
                .filter(|(selection, _)| !selection.is_empty()),
            if input.disabled && forced_palette.is_some() {
                colors.text_disabled
            } else if input.disabled {
                colors.text_muted
            } else {
                colors.editor_foreground
            },
            style,
            window,
            &input.failed,
        );
        let placeholder = (text.is_empty() && !input.placeholder.is_empty()).then(|| {
            shape(
                &input.placeholder,
                None,
                None,
                colors.text_placeholder,
                style,
                window,
                &input.failed,
            )
        });
        let clip = bounds.intersect(&window.content_mask().bounds);
        let spelling_glyphs = if input.spelling.active()
            && input.spelling_eligible()
            && input.editing.marked().is_none()
            && clip.size.width > Pixels::ZERO
            && clip.size.height > Pixels::ZERO
            && let Some(line) = lines.first()
        {
            if let Some(previous) = &input.layout
                && let Some(glyphs) = &previous.spelling_glyphs
                && previous
                    .lines
                    .first()
                    .is_some_and(|old| Arc::ptr_eq(&old.unwrapped_layout, &line.unwrapped_layout))
            {
                Some(glyphs.clone())
            } else {
                let glyphs: Vec<_> = line
                    .unwrapped_layout
                    .runs
                    .iter()
                    .flat_map(|run| &run.glyphs)
                    .map(|glyph| (glyph.index.min(line.len()), glyph.position.x))
                    .collect();
                let starts = glyph_starts(&glyphs);
                Some(
                    glyphs
                        .into_iter()
                        .map(|(index, x)| PositionedGlyph {
                            bytes: index..cluster_end(&starts, index, line.len()),
                            x,
                        })
                        .collect(),
                )
            }
        } else {
            None
        };
        let layout = Rc::new(Layout {
            lines,
            spelling_glyphs,
            display_len: display.len(),
            mask_offsets,
            line_height: style.line_height,
            bounds,
        });

        let cursor = layout.position(input.editing.cursor());
        let width = layout.position(text.len()).x;
        let max_scroll = (width + CARET_WIDTH - bounds.size.width).max(Pixels::ZERO);
        let mut scroll = input.scroll.clamp(Pixels::ZERO, max_scroll);
        scroll = scroll
            .min(cursor.x)
            .max(cursor.x + CARET_WIDTH - bounds.size.width)
            .clamp(Pixels::ZERO, max_scroll);
        let origin = point(bounds.left() - scroll, bounds.top());
        let was_visible = input.completion.visible.get();
        input.completion.visible.set(false);
        input.completion.anchor.set(None);
        if let Some(start) = input.completion.start() {
            let position = layout.position(start);
            let anchor = Bounds::new(origin + position, size(CARET_WIDTH, layout.line_height));
            input.completion.anchor.set(Some(anchor));
            input.completion.visible.set(
                clip.size.width > Pixels::ZERO
                    && clip.size.height > Pixels::ZERO
                    && anchor.intersects(&clip)
                    && completion_room(anchor, window, cx),
            );
        }
        if was_visible != input.completion.visible.get() {
            let view = self.input.downgrade();
            window.on_next_frame(move |_, cx| {
                // Fails only when the view or window has gone.
                view.update(cx, |_, cx| cx.notify()).ok();
            });
        }
        let selection = input.editing.selection();
        let mut selection_quads = Vec::new();
        if !input.disabled && !selection.is_empty() {
            let start = layout.position(selection.start);
            let end = layout.position(selection.end);
            selection_quads.push(fill(
                Bounds::new(
                    point(origin.x + start.x, origin.y),
                    size(end.x - start.x, layout.line_height),
                ),
                selection_color(selection_has_focus(&input.focus, window, cx), cx),
            ));
        }
        let cursor_quad = (!input.disabled
            && selection.is_empty()
            && has_focus(&input.focus, window)
            && (input.blink.visible() || crate::reduced_motion(cx)))
        .then(|| {
            fill(
                Bounds::new(
                    point(origin.x + cursor.x, origin.y),
                    size(CARET_WIDTH, layout.line_height),
                ),
                player.cursor,
            )
        });
        if input.spelling.active() {
            let width = layout
                .lines
                .first()
                .map_or(Pixels::ZERO, |line| line.unwrapped_layout.width);
            self.input.update(cx, |input, cx| {
                input.spelling.update(
                    input.spelling_eligible(),
                    input.editing.text(),
                    |ranges| {
                        if let Some(glyphs) = &layout.spelling_glyphs {
                            let clip = clip.left() - origin.x..clip.right() - origin.x;
                            visible_glyph_ranges(glyphs, width, clip, ranges);
                        }
                    },
                    cx,
                );
            });
        }
        self.input
            .update(cx, |input, _| input.layout = Some(layout.clone()));
        Prepaint {
            layout,
            painted: placeholder,
            selection: selection_quads,
            cursor: cursor_quad,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        if !input.disabled {
            let focus = input.focus.clone();
            let input = self.input.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble {
                    input.update(cx, |input, cx| input.mouse_move(event, window, cx));
                }
            });
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        let layout = prepaint.layout.clone();
        let origin = point(bounds.left() - prepaint.scroll, bounds.top());
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            let placeholder = prepaint.painted.take();
            let lines = placeholder.as_ref().unwrap_or(&layout.lines);
            for line in lines {
                if let Err(error) = line.paint(
                    origin,
                    layout.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                ) {
                    let input = self.input.read(cx);
                    input.failed.report("paint", error);
                }
            }
            if let Some(line) = layout.lines.first()
                && let Some(glyphs) = &layout.spelling_glyphs
            {
                self.input.read(cx).spelling.paint(window, cx, |range| {
                    let metrics = &line.unwrapped_layout;
                    let y = gpui::underline_y_offset(
                        layout.line_height,
                        metrics.ascent,
                        metrics.descent,
                    );
                    glyph_underlines(
                        glyphs,
                        metrics.width,
                        range,
                        origin + point(Pixels::ZERO, y),
                    )
                });
            }
            if let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });
        let scroll = prepaint.scroll;
        self.input.update(cx, |input, _| {
            input.layout = Some(layout);
            input.scroll = scroll;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        completion::State::subscribe(self, cx);
        let rem = crate::ui_font_size(cx);
        let font = crate::ui_font(cx);
        let font_size = rem * 0.875;
        let line_height = 1.618;
        let go = |motion: Motion, select: bool| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.go(motion, select, window, cx)
            }
        };
        let delete = |what| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.delete(what, window, cx)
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
        let listbox = self.accessible_listbox.clone();
        let completion_popup = completion::popup(self, window, cx);
        let name = self.accessible_name();
        let input = div()
            .id(ElementId::View(cx.entity_id()))
            .key_context(
                if self.completion.open() && self.editing.marked().is_none() {
                    "TextCompletion"
                } else if self.completion.pending() && self.editing.marked().is_none() {
                    "TextCompletionPending"
                } else {
                    KEY_CONTEXT
                },
            )
            .track_focus(&self.focus)
            .relative()
            .role(self.a11y_role())
            .when(!name.is_empty(), |input| input.aria_label(name))
            .when(!self.placeholder.is_empty(), |input| {
                input.aria_placeholder(self.placeholder.clone())
            })
            .aria_value(self.accessible_value())
            .when_some(self.description.clone(), |input, description| {
                input.aria_description(description)
            })
            .when(
                self.disabled
                    || self.read_only
                    || self.invalid
                    || self.numeric_accessibility.is_some(),
                |input| {
                    let flags = self.a11y_flags();
                    input.a11y_synthetic_children(move |builder| flags(builder.parent_node()))
                },
            )
            .when(
                self.editable() && self.numeric_accessibility.is_none(),
                |input| {
                    [
                        AccessibleAction::SetValue,
                        AccessibleAction::SetTextSelection,
                        AccessibleAction::ReplaceSelectedText,
                    ]
                    .into_iter()
                    .fold(input, |input, action| {
                        let view = view.clone();
                        input.on_a11y_action(action, move |data, window, cx| {
                            // Fails only when the view or window has gone.
                            view.update(cx, |input, cx| {
                                input.perform_a11y_action(action, data.cloned(), window, cx);
                            })
                            .ok();
                        })
                    })
                },
            )
            .when_some(
                self.numeric_accessibility
                    .as_ref()
                    .filter(|_| self.editable()),
                |input, numeric| {
                    [
                        AccessibleAction::Increment,
                        AccessibleAction::Decrement,
                        AccessibleAction::SetValue,
                    ]
                    .into_iter()
                    .fold(input, |input, action| {
                        let handler = numeric.action.clone();
                        input.on_a11y_action(action, move |data, window, cx| {
                            handler(action, data, window, cx)
                        })
                    })
                },
            )
            .when(self.disabled, |input| {
                input
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_a11y_action(AccessibleAction::Focus, |_, _, _| {})
            })
            .when(!self.disabled, |input| input.cursor(CursorStyle::IBeam))
            .w_full()
            .font(font)
            .map(|input| editor_text(input, font_size, (font_size * line_height).round()))
            .on_action(cx.listener(Self::enter))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up));
        let [undo, redo, ..] = self.editing.menu_items(self.editable(), self.masked);
        let input = input
            .when(undo, |input| {
                input.on_action(cx.listener(|input, _: &history_actions::Undo, window, cx| {
                    input.history(true, window, cx);
                }))
            })
            .when(redo, |input| {
                input.on_action(cx.listener(|input, _: &history_actions::Redo, window, cx| {
                    input.history(false, window, cx);
                }))
            });
        let editor = on!(input,
            Left => go(Motion::Left, false),
            Right => go(Motion::Right, false),
            WordLeft => go(Motion::WordLeft, false),
            WordRight => go(Motion::WordRight, false),
            LineStart => go(Motion::LineStart, false),
            LineEnd => go(Motion::LineEnd, false),
            SelectLeft => go(Motion::Left, true),
            SelectRight => go(Motion::Right, true),
            SelectWordLeft => go(Motion::WordLeft, true),
            SelectWordRight => go(Motion::WordRight, true),
            SelectLineStart => go(Motion::LineStart, true),
            SelectLineEnd => go(Motion::LineEnd, true),
            Backspace => delete(Deletion::Grapheme(Backward)),
            Delete => delete(Deletion::Grapheme(Forward)),
            DeleteWordBackward => delete(Deletion::Word(Backward)),
            DeleteWordForward => delete(Deletion::Word(Forward)),
            DeleteToLineStart => delete(Deletion::LineStart),
            DeleteToLineEnd => delete(Deletion::LineEnd),
            SelectAll => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if this.disabled { return; }
                this.change_selection(window, cx, |editing| editing.select(0..editing.text().len()));
            },
            Copy => |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if this.copy(cx) { tracing::debug!(length = this.editing.selection().len(), "copied"); }
            },
            Cut => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.cut(window, cx);
            },
            Paste => |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if !this.editable() { return; }
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let Some(text) = SingleLine.normalize(&text, None).into_edit() else {
                        return;
                    };
                    let range = this.editing.replacement_range(None);
                    let limited = this.limit_input(&range, &text, true, cx).unwrap_or_default();
                    if limited.is_empty() && !text.is_empty() {
                        return;
                    }
                    tracing::debug!(length = limited.len(), "pasted");
                    this.edit(range, limited, Edit::Other, window, cx);
                }
            },
        )
        .child(TextElement { input: cx.entity() })
        .when(self.show_focus_ring && !crate::text_field::field_frame_has_focus() && !self.disabled && self.focus.is_focused(window) && window.last_input_was_keyboard(), |input| {
            input.child(crate::button::focus_ring(cx))
        });
        let editor = completion::listeners(editor, cx).children(completion_popup);
        let editor = if self.is_disabled() {
            editor
        } else {
            crate::text_input::context_menu::editor_menu(
                editor,
                cx.weak_entity(),
                &self.menu,
                Self::prepare_menu,
                cx,
            )
        };
        let input = InputAccessibility {
            element: editor,
            input: cx.entity(),
            listbox,
            status: self.accessible_status.clone(),
            snapshot: self.accessible_snapshot.clone(),
            node_id: gpui::accesskit::NodeId(0),
        };
        completion::field_context(input, KEY_CONTEXT, self.completion.provider.is_some())
    }
}

// Delegates the input element and records the same nodes passed to GPUI.
struct InputAccessibility<E> {
    element: E,
    input: Entity<TextInput>,
    listbox: crate::ListBoxState,
    status: Option<SharedString>,
    snapshot: Rc<RefCell<Option<gpui::accesskit::TreeUpdate>>>,
    node_id: gpui::accesskit::NodeId,
}
impl<E: Element> Element for InputAccessibility<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }
    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.node_id = crate::a11y_producer::node_id(id);
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let prepaint = self
            .element
            .prepaint(id, inspector_id, bounds, layout, window, cx);
        let mut parent = Node::new(self.element.a11y_role().unwrap_or(Role::TextInput));
        self.element.write_a11y_info(&mut parent);
        let scale = window.scale_factor();
        parent.set_bounds(gpui::accesskit::Rect {
            x0: (f32::from(bounds.origin.x) * scale) as f64,
            y0: (f32::from(bounds.origin.y) * scale) as f64,
            x1: (f32::from(bounds.origin.x + bounds.size.width) * scale) as f64,
            y1: (f32::from(bounds.origin.y + bounds.size.height) * scale) as f64,
        });
        // Prepare one payload; both native publication and headless inspection consume it.
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        let input = self.input.read(cx);
        let value = input.accessible_value();
        parent.set_value(value.to_string());
        // TODO(atspi-editable-text): accesskit_unix 0.24.2 registers EditableText
        // with only set_text_contents implemented (src/atspi/interfaces/editable_text.rs).
        // Update when insert, copy, cut, delete and paste stop returning NotSupported.
        // https://github.com/Riso-platform-factory/YARD/issues/83
        let run_id = self.synthetic_node_id("text-run");
        let source = input.editing.committed_text();
        let offsets: Vec<_> = source
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(source.len()))
            .collect();
        // Index shaped glyphs once, preserving GPUI's first matching glyph in
        // paint order even when bidi runs have a different logical order.
        let mut glyphs: Vec<_> = input
            .layout
            .as_ref()
            .and_then(|layout| layout.lines.first())
            .map(|line| {
                line.unwrapped_layout
                    .runs
                    .iter()
                    .flat_map(|run| &run.glyphs)
                    .enumerate()
                    .map(|(order, glyph)| (glyph.index, order, f32::from(glyph.position.x)))
                    .collect()
            })
            .unwrap_or_default();
        glyphs.sort_by_key(|glyph| glyph.0);
        let mut first = (usize::MAX, 0.);
        for glyph in glyphs.iter_mut().rev() {
            if glyph.1 < first.0 {
                first = (glyph.1, glyph.2);
            }
            glyph.2 = first.1;
        }
        let origin = glyphs.first().map_or(0., |glyph| glyph.2);
        let run = crate::text_area::runs::single_line_node(&value, |offset| {
            let source_offset = if input.masked {
                offsets[(offset / BULLET.len()).min(offsets.len() - 1)]
            } else {
                offset
            };
            let display_offset = input.layout.as_ref().map_or(source_offset, |layout| {
                layout.display_offset(source_offset).min(layout.display_len)
            });
            let index = glyphs.partition_point(|glyph| glyph.0 < display_offset);
            glyphs.get(index).map_or_else(
                || {
                    input
                        .layout
                        .as_ref()
                        .and_then(|layout| layout.lines.first())
                        .map_or(0., |line| f32::from(line.unwrapped_layout.width))
                },
                |glyph| glyph.2,
            ) - origin
        });
        let caret = input
            .editing
            .marked()
            .map_or(input.editing.cursor(), |range| range.start);
        let anchor = if input.editing.marked().is_some() {
            caret
        } else {
            input.editing.anchor()
        };
        let (run_starts, _) = crate::text_area::runs::single_line_boundaries(source, input.masked);
        let position = |offset| gpui::accesskit::TextPosition {
            node: run_id,
            character_index: run_starts.partition_point(|i| *i < offset),
        };
        parent.set_text_selection(gpui::accesskit::TextSelection {
            anchor: position(anchor),
            focus: position(caret),
        });
        children.push(run_id);
        nodes.push((run_id, run));
        if let Some(status) = &self.status {
            let id = self.synthetic_node_id("search-status");
            let mut node = Node::new(Role::Status);
            node.set_label(status.as_str());
            node.set_live(gpui::accesskit::Live::Polite);
            node.set_live_atomic();
            children.push(id);
            nodes.push((id, node));
        }
        parent.set_children(children);
        input.a11y_flags()(&mut parent);
        if let Some(id) = self.listbox.active_descendant() {
            parent.set_active_descendant(id);
        }
        nodes.extend(input.completion.accessibility(self.node_id, &mut parent));
        nodes.push((self.node_id, parent));
        crate::a11y_producer::record(window, cx, nodes.clone());
        *self.snapshot.borrow_mut() = Some(gpui::accesskit::TreeUpdate {
            nodes,
            tree: None,
            tree_id: gpui::accesskit::TreeId::ROOT,
            focus: self.node_id,
        });
        prepaint
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }
    fn write_a11y_info(&self, node: &mut Node) {
        self.element.write_a11y_info(node);
    }
    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
        if let Some(tree) = self.snapshot.borrow().as_ref() {
            for (id, node) in &tree.nodes {
                if *id == self.node_id {
                    *builder.parent_node() = node.clone();
                } else {
                    builder.push_child(*id, node.clone());
                }
            }
            if let Some((_, node)) = tree.nodes.iter().find(|(id, _)| *id == self.node_id) {
                builder.parent_node().set_children(node.children().to_vec());
            }
        }
    }
}

impl<E> InputAccessibility<E> {
    // Mirrors GPUI's documented synthetic-child identity derivation.
    fn synthetic_node_id(&self, key: impl std::hash::Hash) -> gpui::accesskit::NodeId {
        crate::a11y_producer::synthetic(self.node_id, key)
    }
}

#[cfg(test)]
mod tests;

impl TextInput {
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
impl completion::Host for TextInput {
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
            "enter" => self.enter(&Enter, window, cx),
            _ => cx.propagate(),
        }
    }
    fn completion_enabled(&self) -> bool {
        self.focused && !self.disabled && !self.read_only && !self.masked
    }
    fn completion_insert(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editable() {
            return false;
        }
        let Some(text) = SingleLine.normalize(text, None).into_edit() else {
            return false;
        };
        if self.limit_input(&range, &text, false, cx).is_none() {
            return false;
        }
        self.edit(range, &text, Edit::Other, window, cx);
        true
    }
}

pub(crate) fn completion_room(anchor: Bounds<Pixels>, window: &Window, cx: &App) -> bool {
    let margin = crate::Space::S8.px(window, cx);
    let row = crate::menu::MenuRows::new(window, cx).entry;
    window.viewport_size().width > margin * 2.
        && (anchor.top() - margin).max(window.viewport_size().height - anchor.bottom() - margin)
            >= row
}
