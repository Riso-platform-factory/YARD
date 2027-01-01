//! Uses Zed's scrollbar at revision ddb90e5e89d346f21847281727e1644b8bb2cc37,
//! licensed GPL-3.0-or-later. Copyright Zed Industries, Inc.

mod accessibility;
pub(crate) mod controls;
mod heights;

use crate::{
    Label, Reveal, ScrollAxes, Space, TextColor,
    button::focus_ring,
    color,
    scroll::scrollbars,
    theming::{ui_density, virtual_list_keys::*},
    ui_font_size,
};
use accessibility::RowAccessibility;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, DispatchPhase, Element,
    ElementId, EventEmitter, FocusHandle, Focusable, FollowMode, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, InteractiveElement, IntoElement, LayoutId, List,
    ListAlignment, ListOffset, ListSizingBehavior, ListState, ParentElement, Pixels, Point, Render,
    Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div,
    list, point, size,
};
use heights::RowHeights;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, hash_map::Entry},
    ops::Range,
    rc::Rc,
};
use ui::{FluentBuilder, ScrollableHandle, ScrollbarRevealPolicy, WithScrollbar};

type ItemId = dyn Fn(usize, &App) -> ElementId;
type RenderItem = dyn Fn(usize, VirtualListItemContext, &mut Window, &mut App) -> VirtualListRow;

// GPUI rounds the offset within a row to f32. A subpixel remainder is already at the edge.
const EDGE_TOLERANCE: f64 = 1.;

/// The content of a row. Its height is measured from its layout.
pub struct VirtualListRow {
    content: AnyElement,
    label: Option<SharedString>,
}

impl VirtualListRow {
    pub fn new(content: impl IntoElement) -> Self {
        Self {
            content: content.into_any_element(),
            label: None,
        }
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// State supplied to a row builder.
#[derive(Clone, Copy, Debug, Default)]
pub struct VirtualListItemContext {
    pub is_active: bool,
    pub is_focused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VirtualListEvent {
    ActiveChanged { index: Option<usize> },
    Activated { index: usize },
    FollowChanged { following: bool },
}

/// A refused change to the list's item count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VirtualListError {
    InvalidRange { range: Range<usize>, count: usize },
    CountOverflow,
}

impl std::fmt::Display for VirtualListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRange { range, count } => {
                write!(
                    f,
                    "splice range {range:?} is outside a list of {count} items"
                )
            }
            Self::CountOverflow => f.write_str("splice would overflow the list item count"),
        }
    }
}

impl std::error::Error for VirtualListError {}

/// A vertical list that builds and measures rows on demand.
pub struct VirtualList {
    id: ElementId,
    name: SharedString,
    focus: FocusHandle,
    controls: Rc<RefCell<controls::Controls>>,
    was_focused: bool,
    active: Option<usize>,
    active_moved: bool,
    reveal: Reveal,
    drawn: Rc<RefCell<DrawnRows>>,
    state: ListState,
    heights: Rc<RefCell<RowHeights>>,
    drag_max: Rc<Cell<Option<f64>>>,
    item_id: Rc<ItemId>,
    render_item: Rc<RenderItem>,
    empty_text: Option<SharedString>,
    follow: Rc<Cell<FollowState>>,
    reported_following: bool,
    scale: Option<(Pixels, Pixels, theme::UiDensity)>,
    estimate: Option<(Space, f32)>,
    warned_duplicate_id: Rc<Cell<bool>>,
}

impl EventEmitter<VirtualListEvent> for VirtualList {}

impl Focusable for VirtualList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl VirtualList {
    /// Creates a list from a row count and two on-demand callbacks.
    ///
    /// Each row ID must be unique within the list and stable as indices shift.
    /// Store any row state that must survive scrolling off-screen in your model.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        count: usize,
        item_id: impl Fn(usize, &App) -> ElementId + 'static,
        render_item: impl Fn(usize, VirtualListItemContext, &mut Window, &mut App) -> VirtualListRow
        + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let overdraw = Space::S48.rems(cx).to_pixels(ui_font_size(cx)) * 3.;
        let minimum = Space::S8.rems(cx).to_pixels(ui_font_size(cx));
        Self {
            id: id.into(),
            name: name.into(),
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            controls: Rc::default(),
            was_focused: false,
            active: (count > 0).then_some(0),
            active_moved: false,
            reveal: Reveal::Keep,
            drawn: Rc::default(),
            state: ListState::new(count, ListAlignment::Top, overdraw),
            heights: Rc::new(RefCell::new(RowHeights::new(count, minimum))),
            drag_max: Rc::new(Cell::new(None)),
            item_id: Rc::new(item_id),
            render_item: Rc::new(render_item),
            empty_text: None,
            follow: Rc::new(Cell::new(FollowState::Off)),
            reported_following: false,
            scale: None,
            estimate: None,
            warned_duplicate_id: Rc::new(Cell::new(false)),
        }
    }

    pub fn count(&self) -> usize {
        self.state.item_count()
    }

    /// Compare totals on an overflowing list outside a drag. GPUI clamps the
    /// scrollbar range at zero and freezes it while the thumb is being dragged.
    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_height_totals(&self) -> (Pixels, Pixels) {
        (
            pixels(self.heights.borrow().total(0.)),
            self.state.max_offset_for_scrollbar().y + self.state.viewport_bounds().size.height,
        )
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// The rows intersecting the viewport in the most recent layout.
    pub fn visible_range(&self) -> Range<usize> {
        self.drawn.borrow().visible.clone()
    }

    /// The rows painted in the most recent layout, including overdraw.
    pub fn built_range(&self) -> Range<usize> {
        self.drawn.borrow().built_range()
    }

    /// Changes the active row, clamping to the list. A requested reveal runs on layout.
    pub fn set_active(&mut self, index: Option<usize>, reveal: Reveal, cx: &mut Context<Self>) {
        self.active_moved = true;
        let index = self
            .count()
            .checked_sub(1)
            .and_then(|last| index.map(|index| index.min(last)));
        if reveal == Reveal::Nearest
            && index
                .zip(self.active)
                .is_some_and(|(next, previous)| next < previous)
        {
            self.pause_following(cx);
        }
        self.change_active(index, cx);
        if reveal == Reveal::Nearest {
            self.reveal_active(cx);
        }
    }

    fn default_active(&self) -> Option<usize> {
        self.count()
            .checked_sub(1)
            .map(|last| if self.follow.get().enabled() { last } else { 0 })
    }

    fn active_after_edit(&self, index: Option<usize>) -> Option<usize> {
        self.count().checked_sub(1).map(|last| {
            if !self.active_moved && self.is_following_bottom() {
                last
            } else {
                index.unwrap_or(0).min(last)
            }
        })
    }

    fn change_active(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.active != index {
            self.active = index;
            tracing::trace!(?index, "virtual list active row changed");
            cx.emit(VirtualListEvent::ActiveChanged { index });
            cx.notify();
        }
    }

    fn reveal_active(&mut self, cx: &mut Context<Self>) {
        if self.active.is_some() {
            self.reveal = Reveal::Nearest;
            cx.notify();
        }
    }

    fn read_active(&mut self, down: bool, distance: Pixels, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.active else {
            return false;
        };
        let heights = self.heights.borrow();
        let hint = heights.hint();
        let Some(row) = heights.measured_range(index, hint) else {
            return false;
        };
        let view = f64::from(self.state.viewport_bounds().size.height);
        if view <= 0. || row.end - row.start <= view {
            return false;
        }
        // GPUI anchors past the last row until the next layout at the end.
        let max = (heights.total(hint) - view).max(0.);
        let top = heights
            .offset(self.state.logical_scroll_top(), hint)
            .clamp(0., max);
        if row.end <= top || row.start >= top + view {
            return false;
        }

        let bottom = row.end - view;
        let last = index + 1 == self.count();
        let distance = f64::from(distance);
        let target = if down {
            if bottom - top < EDGE_TOLERANCE {
                if last && matches!(self.follow.get(), FollowState::Paused { .. }) {
                    drop(heights);
                    transition(&self.follow, &self.state, FollowEvent::ReachedEnd);
                    self.report_following(cx);
                }
                // A reveal here would take a following list back to the row's top.
                return last;
            }
            (top + distance).min(bottom)
        } else {
            if top - row.start < EDGE_TOLERANCE {
                return false;
            }
            (top - distance).max(row.start)
        };
        self.state.scroll_to(heights.anchor(target, hint));
        drop(heights);
        if target < top {
            self.pause_following(cx);
        } else if last && bottom - target < EDGE_TOLERANCE {
            transition(&self.follow, &self.state, FollowEvent::ReachedEnd);
            self.report_following(cx);
        }
        tracing::trace!(
            index,
            delta = target - top,
            "virtual list row scrolled by key"
        );
        cx.notify();
        true
    }

    fn move_page(&mut self, direction: isize, cx: &mut Context<Self>) {
        let rows = self.visible_range().len().max(1) as isize;
        let distance = self.state.viewport_bounds().size.height * 0.9;
        self.move_active(direction * rows, distance, cx);
    }

    fn move_active(&mut self, step: isize, distance: Pixels, cx: &mut Context<Self>) {
        if self.read_active(step > 0, distance, cx) {
            return;
        }
        if let Some(last) = self.count().checked_sub(1) {
            let index = self.active.or_else(|| self.default_active()).unwrap_or(0);
            let next = index.saturating_add_signed(step).min(last);
            if self.active == Some(next) {
                self.reveal_active(cx);
            } else {
                self.set_active(Some(next), Reveal::Nearest, cx);
            }
        }
    }

    fn move_last(&mut self, cx: &mut Context<Self>) {
        if let Some(last) = self.count().checked_sub(1) {
            self.active_moved = !self.follow.get().enabled();
            self.change_active(Some(last), cx);
            if self.follow.get().enabled() {
                self.scroll_to_end(cx);
                self.reveal_active(cx);
            } else {
                self.scroll_to_item(last, cx);
            }
        }
    }

    fn activate(&self, index: usize, via: &'static str, cx: &mut Context<Self>) {
        let _span = tracing::info_span!("virtual-list-activate", index, via).entered();
        cx.emit(VirtualListEvent::Activated { index });
        tracing::debug!("list row activated");
    }

    pub fn set_empty_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.empty_text = Some(text.into());
        cx.notify();
    }

    /// Supplies a size hint for rows that have yet to be measured.
    pub fn set_estimated_item_height(
        &mut self,
        estimate: Option<(Space, f32)>,
        cx: &mut Context<Self>,
    ) {
        self.estimate = estimate.filter(|(_, factor)| factor.is_finite() && *factor > 0.);
        cx.notify();
    }

    pub fn splice(
        &mut self,
        range: Range<usize>,
        added: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), VirtualListError> {
        self.splice_inner(range, added, false, cx)
    }

    pub fn push(&mut self, added: usize, cx: &mut Context<Self>) {
        let count = self.count();
        // splice reports an item-count overflow.
        self.splice(count..count, added, cx).ok();
    }

    pub fn prepend_keeping_position(&mut self, added: usize, cx: &mut Context<Self>) {
        // splice reports an item-count overflow.
        self.splice_inner(0..0, added, true, cx).ok();
    }

    fn splice_inner(
        &mut self,
        range: Range<usize>,
        added: usize,
        keep_position: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), VirtualListError> {
        let count = self.count();
        let removed = range.len();
        let total = if range.start <= range.end && range.end <= count {
            (count - removed)
                .checked_add(added)
                .ok_or(VirtualListError::CountOverflow)
        } else {
            Err(VirtualListError::InvalidRange {
                range: range.clone(),
                count,
            })
        };
        let _span = tracing::info_span!(
            "virtual-list-splice",
            removed,
            added,
            total = total.as_ref().copied().unwrap_or(count),
        )
        .entered();
        if let Err(error) = total {
            tracing::warn!(%error, "list splice refused");
            log::warn!("list splice refused: {error}");
            return Err(error);
        }

        if keep_position && count != 0 && added != 0 && !self.is_following_bottom() {
            // GPUI only shifts an explicit anchor. At the untouched top it may have none.
            self.state.scroll_to(self.state.logical_scroll_top());
        }
        {
            let mut controls = self.controls.borrow_mut();
            controls.rows = std::mem::take(&mut controls.rows)
                .into_iter()
                .filter_map(|(index, members)| {
                    if range.contains(&index) {
                        None
                    } else {
                        Some((
                            if index >= range.end {
                                index - removed + added
                            } else {
                                index
                            },
                            members,
                        ))
                    }
                })
                .collect();
            if let Some((index, _)) = controls.focused.as_mut() {
                if range.contains(index) {
                    controls.removed = true;
                } else if *index >= range.end {
                    *index = *index - removed + added;
                }
            }
        }
        let active_removed = self.active.is_some_and(|index| range.contains(&index));
        let shifted = self.active.map(|index| {
            if index >= range.end {
                index - removed + added
            } else if active_removed {
                range.start
            } else {
                index
            }
        });
        self.heights.borrow_mut().splice(range.clone(), added);
        let edited_tail = range.end == count && (added > 0 || removed > 0);
        self.state.splice(range, added);
        if edited_tail {
            transition(&self.follow, &self.state, FollowEvent::LastRowReleased);
        }
        self.change_active(self.active_after_edit(shifted), cx);
        if count == 0 && added != 0 && !self.is_following_bottom() {
            self.state.scroll_to(ListOffset::default());
        }
        tracing::debug!("list items spliced");
        cx.notify();
        Ok(())
    }

    pub fn reset(&mut self, count: usize, cx: &mut Context<Self>) {
        let _span = tracing::info_span!("virtual-list-reset", total = count).entered();
        if self.controls.borrow().focused.is_some() {
            self.controls.borrow_mut().removed = true;
        }
        let top = self.state.logical_scroll_top();
        self.state.reset(count);
        if !self.is_following_bottom() {
            self.state.scroll_to(top);
        }
        transition(&self.follow, &self.state, FollowEvent::Reset);
        self.change_active(self.active_after_edit(self.active), cx);
        self.heights.borrow_mut().reset(count);
        self.drag_max.set(None);
        tracing::debug!("list reset");
        cx.notify();
    }

    pub fn remeasure_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.count() {
            self.remeasure_items(index..index + 1, cx);
        }
    }

    pub fn remeasure_items(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if range.start < range.end && range.end <= self.count() {
            if range.end == self.count() {
                transition(&self.follow, &self.state, FollowEvent::LastRowReleased);
            }
            self.state.remeasure_items(range);
            cx.notify();
        }
    }

    pub fn remeasure(&mut self, cx: &mut Context<Self>) {
        transition(&self.follow, &self.state, FollowEvent::LastRowReleased);
        self.state.remeasure();
        cx.notify();
    }

    pub fn is_following_bottom(&self) -> bool {
        self.follow.get().is_following()
    }

    pub fn set_keep_at_bottom(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.follow.get().enabled() == enabled {
            return;
        }
        transition(&self.follow, &self.state, FollowEvent::Keep(enabled));
        self.report_following(cx);
        if !self.active_moved {
            self.change_active(self.default_active(), cx);
        }
        cx.notify();
    }

    pub fn pause_following(&mut self, cx: &mut Context<Self>) {
        transition(&self.follow, &self.state, FollowEvent::Pause);
        self.report_following(cx);
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        let _span =
            tracing::info_span!("virtual-list-scroll-to-end", total = self.count()).entered();
        self.state.scroll_to_end();
        transition(&self.follow, &self.state, FollowEvent::ScrollToEnd);
        self.report_following(cx);
        tracing::debug!("scrolled to list end");
        cx.notify();
    }

    pub fn scroll_to_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = self.count();
        if index >= count || (index == count - 1 && self.is_following_bottom()) {
            return;
        }
        self.state.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: Pixels::ZERO,
        });
        transition(&self.follow, &self.state, FollowEvent::Pause);
        self.report_following(cx);
        cx.notify();
    }

    fn report_following(&mut self, cx: &mut Context<Self>) {
        let following = self.is_following_bottom();
        if self.reported_following != following {
            let _span = tracing::info_span!("virtual-list-follow", following).entered();
            self.reported_following = following;
            cx.emit(VirtualListEvent::FollowChanged { following });
            tracing::debug!("list following changed");
            cx.notify();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FollowState {
    Off,
    Following,
    ReadingTallRow { check_end: bool },
    Paused { check_end: bool },
}

impl FollowState {
    fn enabled(self) -> bool {
        self != Self::Off
    }

    fn is_following(self) -> bool {
        matches!(self, Self::Following | Self::ReadingTallRow { .. })
    }

    fn needs_end_check(self) -> bool {
        matches!(
            self,
            Self::Paused { check_end: true } | Self::ReadingTallRow { check_end: true }
        )
    }
}

enum FollowEvent {
    Keep(bool),
    CheckEnd(bool),
    ReachedEnd,
    ScrollToEnd,
    Pause,
    RevealTallLast,
    LastRowReleased,
    Reset,
}

fn transition(follow: &Cell<FollowState>, state: &ListState, event: FollowEvent) {
    use FollowEvent::*;
    use FollowState::*;

    let current = follow.get();
    let next = match (current, event) {
        (Off, Keep(true)) => Following,
        (Off, _) | (_, Keep(false)) => Off,
        (_, ScrollToEnd | ReachedEnd) => Following,
        (_, Pause) | (Paused { .. }, Reset) => Paused { check_end: false },
        (Following | ReadingTallRow { .. }, RevealTallLast) => ReadingTallRow { check_end: false },
        (ReadingTallRow { .. }, LastRowReleased | Reset) => Following,
        (ReadingTallRow { .. }, CheckEnd(check_end)) => ReadingTallRow { check_end },
        (Paused { .. }, CheckEnd(check_end)) => Paused { check_end },
        _ => return,
    };
    follow.set(next);
    if (current == Following) != (next == Following) {
        // GPUI can resume Tail during any layout at the end, even after a pause.
        state.set_follow_mode(if next == Following {
            FollowMode::Tail
        } else {
            FollowMode::Normal
        });
    }
}

fn defer_follow_update(list: WeakEntity<VirtualList>, cx: &mut App) {
    cx.defer(move |cx| {
        // Fails only when the view or window has gone.
        list.update(cx, |list, cx| list.report_following(cx)).ok();
    });
}

impl Render for VirtualList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty_text = (self.count() == 0).then(|| {
            self.empty_text
                .clone()
                .unwrap_or_else(|| yard_i18n::t(cx, "yard_ui.no_items"))
        });

        let scale = (window.rem_size(), ui_font_size(cx), ui_density(cx));
        let minimum = Space::S8.px(window, cx);
        let mut heights = self.heights.borrow_mut();
        heights.minimum = minimum;
        heights.estimate = self
            .estimate
            .map(|(step, factor)| step.px(window, cx) * factor)
            .filter(|height| f32::from(*height).is_finite())
            .map(|height| height.max(minimum));
        if self.scale.is_some_and(|previous| previous != scale) {
            self.state.remeasure();
        }
        self.scale = Some(scale);
        drop(heights);

        let is_focused = self.focus.is_focused(window);
        let control_focused = !is_focused && self.focus.contains_focused(window, cx);
        let keyboard_focus = is_focused && window.last_input_was_keyboard();
        let entering_with_keyboard = keyboard_focus && !self.was_focused;
        self.was_focused = is_focused;
        let active = self.active;
        let reveal = std::mem::replace(&mut self.reveal, Reveal::Keep);
        let reveal = active.filter(|_| reveal == Reveal::Nearest || entering_with_keyboard);
        let count = self.count();
        {
            let mut controls = self.controls.borrow_mut();
            for member in controls.rows.values().flatten() {
                member.drawn.set(false);
            }
            controls.owned_focus_before_layout = controls
                .focused
                .as_ref()
                .is_some_and(|(_, focus)| focus.is_focused(window));
        }
        let controls = self.controls.clone();
        let item_id = self.item_id.clone();
        let render_item = self.render_item.clone();
        let hover = color("ghost_element_hover", cx);
        let frame = Rc::new(RefCell::new(FrameRows::default()));
        let row_frame = frame.clone();
        let warned_duplicate_id = self.warned_duplicate_id.clone();
        let entity = cx.weak_entity();
        let build_row = move |index, window: &mut Window, cx: &mut App| {
            tracing::trace!(index, "building virtual list row");
            let id = row_frame
                .borrow_mut()
                .row_id(item_id(index, cx), index, &warned_duplicate_id);
            let is_active = active == Some(index);
            let row = render_item(
                index,
                VirtualListItemContext {
                    is_active,
                    is_focused,
                },
                window,
                cx,
            );
            let accessibility = RowAccessibility::new(index, count, row.label, is_active, cx);
            let scope = controls::Scope {
                index,
                controls: controls.clone(),
                entity: entity.clone(),
                owners: Rc::default(),
            };
            let entity = entity.clone();
            let child = div()
                .id(id)
                .relative()
                .w_full()
                .min_h(minimum)
                .when_some(hover, |row, hover| row.hover(|style| style.bg(hover)))
                .on_click(move |_, window, cx| {
                    // Fails only when the view or window has gone.
                    entity
                        .update(cx, |list, cx| {
                            if index < list.count() {
                                list.focus.focus(window, cx);
                                let reveal = if list.visible_range() == (index..index + 1) {
                                    Reveal::Keep
                                } else {
                                    Reveal::Nearest
                                };
                                list.set_active(Some(index), reveal, cx);
                                list.activate(index, "click", cx);
                            }
                        })
                        .ok();
                })
                .child(row.content)
                .when(is_active && keyboard_focus, |row| row.child(focus_ring(cx)));
            let child = accessibility
                .attach(child, control_focused)
                .into_any_element();
            ListRow {
                child: Some(child),
                frame: row_frame.clone(),
                scope,
            }
            .into_any_element()
        };
        let rows = list(self.state.clone(), build_row.clone())
            .with_sizing_behavior(ListSizingBehavior::Auto)
            .size_full();
        let scroll = ListScroll {
            state: self.state.clone(),
            heights: self.heights.clone(),
            drag_max: self.drag_max.clone(),
            entity: cx.weak_entity(),
            follow: self.follow.clone(),
            reported_following: self.reported_following,
        };
        let mut scrollbar = scrollbars(
            ScrollAxes::Vertical,
            (self.id.clone(), "scrollbar"),
            &scroll,
        );
        if self.follow.get().enabled() {
            scrollbar = scrollbar.reveal_policy(ScrollbarRevealPolicy::ScrollOnly);
        }

        let drawn = self.drawn.clone();
        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_key_down(|event, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                }
            })
            .on_action(cx.listener(|list, _: &MoveUp, window, cx| {
                if !list.focus.is_focused(window) {
                    list.leave_control("arrow", window, cx);
                }
                list.move_active(-1, window.line_height() * 3., cx);
            }))
            .on_action(cx.listener(|list, _: &MoveDown, window, cx| {
                if !list.focus.is_focused(window) {
                    list.leave_control("arrow", window, cx);
                }
                list.move_active(1, window.line_height() * 3., cx);
            }))
            .on_action(
                cx.listener(|list, _: &ControlNext, window, cx| {
                    list.control_tab(false, window, cx)
                }),
            )
            .on_action(cx.listener(|list, _: &ControlPrevious, window, cx| {
                list.control_tab(true, window, cx)
            }))
            .on_action(cx.listener(|list, _: &ControlEscape, window, cx| {
                if list.controls.borrow().focused.is_some() {
                    list.leave_control("escape", window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|list, _: &PageUp, _, cx| list.move_page(-1, cx)))
            .on_action(cx.listener(|list, _: &PageDown, _, cx| list.move_page(1, cx)))
            .on_action(cx.listener(|list, _: &MoveFirst, _, cx| {
                if list.count() > 0 {
                    list.pause_following(cx);
                    list.set_active(Some(0), Reveal::Keep, cx);
                    list.scroll_to_item(0, cx);
                }
            }))
            .on_action(cx.listener(|list, _: &MoveLast, _, cx| list.move_last(cx)))
            .on_action(cx.listener(|list, _: &Activate, window, cx| {
                if !list.focus.is_focused(window) {
                    cx.propagate();
                    return;
                }
                if let Some(index) = list.active {
                    list.activate(index, "key", cx);
                }
            }))
            .role(Role::List)
            .aria_label(self.name.clone())
            .aria_size_of_set(count)
            .a11y_synthetic_children(move |builder| {
                let drawn = drawn.borrow();
                let root = builder.parent_node();
                if !control_focused
                    && let Some(active) = active
                    && let Some(index) = drawn.indices.iter().position(|&index| index == active)
                    && let Some(child) = root.children().get(index).copied()
                {
                    root.set_active_descendant(child);
                }
            })
            .child(ListViewport {
                rows,
                scroll,
                frame,
                drawn: self.drawn.clone(),
                reveal: reveal.map(|index| RevealRow {
                    index,
                    build_row: Box::new(build_row),
                }),
            })
            .when_some(empty_text, |root, text| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .p(Space::S8.rems(cx))
                        .child(Label::new(text).color(TextColor::Muted)),
                )
            })
            .custom_scrollbars(scrollbar, window, cx)
    }
}

#[derive(Clone)]
struct ListScroll {
    state: ListState,
    heights: Rc<RefCell<RowHeights>>,
    drag_max: Rc<Cell<Option<f64>>>,
    entity: WeakEntity<VirtualList>,
    follow: Rc<Cell<FollowState>>,
    reported_following: bool,
}

impl ListScroll {
    fn max_scroll(&self, extent: f64) -> f64 {
        (extent - f64::from(f32::from(self.viewport().size.height))).max(0.)
    }

    fn scrollbar_max(&self, heights: &RowHeights) -> f64 {
        self.drag_max
            .get()
            .unwrap_or_else(|| self.max_scroll(heights.scrollbar_extent()))
    }

    fn wheel(&self, delta: Pixels, view: gpui::EntityId, cx: &mut App) -> bool {
        if self.state.item_count() == 0 {
            return false;
        }
        let heights = self.heights.borrow();
        let hint = heights.hint();
        let max = self.max_scroll(heights.total(hint));
        let top = self.state.logical_scroll_top();
        let current = heights.offset(top, hint).clamp(0., max);
        let target = (current - f64::from(f32::from(delta))).clamp(0., max);
        let moved = target != current;
        if moved {
            if target == max && delta < Pixels::ZERO && heights.measured_from(top.item_ix) {
                self.state.scroll_to_end();
            } else {
                let was_following = self.follow.get().is_following();
                self.state.scroll_to(heights.anchor(target, hint));
                transition(&self.follow, &self.state, FollowEvent::Pause);
                if was_following {
                    defer_follow_update(self.entity.clone(), cx);
                }
            }
        }
        transition(
            &self.follow,
            &self.state,
            FollowEvent::CheckEnd(delta < Pixels::ZERO && (moved || target == max)),
        );
        if moved || self.follow.get().needs_end_check() {
            cx.notify(view);
        }
        moved
    }
}

impl ScrollableHandle for ListScroll {
    fn max_offset(&self) -> Point<Pixels> {
        let heights = self.heights.borrow();
        point(Pixels::ZERO, pixels(self.scrollbar_max(&heights)))
    }

    fn set_offset(&self, point: Point<Pixels>) {
        let heights = self.heights.borrow();
        let max = self.scrollbar_max(&heights);
        if max > 0. && -point.y >= pixels(max) {
            self.state.scroll_to_end();
            transition(&self.follow, &self.state, FollowEvent::ScrollToEnd);
        } else {
            // Map the thumb's position along the track to the full estimated
            // scroll range, including rows that haven't been measured yet.
            let progress = if max > 0. {
                (f64::from(f32::from(-point.y)) / max).clamp(0., 1.)
            } else {
                0.
            };
            let hint = heights.hint();
            let target = progress * self.max_scroll(heights.total(hint));
            self.state.scroll_to(heights.anchor(target, hint));
            transition(&self.follow, &self.state, FollowEvent::Pause);
        }
    }

    fn offset(&self) -> Point<Pixels> {
        let heights = self.heights.borrow();
        let max = self.scrollbar_max(&heights);
        let offset = if self.follow.get() == FollowState::Following {
            max
        } else {
            let hint = heights.hint();
            let full_max = self.max_scroll(heights.total(hint));
            if full_max > 0. {
                let current = heights.offset(self.state.logical_scroll_top(), hint);
                max * (current / full_max).clamp(0., 1.)
            } else {
                0.
            }
        };
        point(Pixels::ZERO, -pixels(offset))
    }

    fn viewport(&self) -> Bounds<Pixels> {
        self.state.viewport_bounds()
    }

    fn drag_started(&self) {
        self.drag_max
            .set(Some(self.scrollbar_max(&self.heights.borrow())));
        self.state.scrollbar_drag_started();
    }

    fn drag_ended(&self) {
        self.drag_max.set(None);
        self.state.scrollbar_drag_ended();
    }
}

fn pixels(value: f64) -> Pixels {
    // ui-rules: converts a computed scroll coordinate back to GPUI pixels.
    gpui::px(value as f32)
}

#[derive(Default)]
struct FrameRows {
    control_warning: Rc<Cell<bool>>,
    ids: HashMap<ElementId, usize>,
    duplicate_id: bool,
    measurements: Vec<(usize, LayoutId)>,
    elements: Vec<AnyElement>,
    drawn: DrawnRows,
    viewport: Bounds<Pixels>,
    retrying: bool,
}

#[derive(Default)]
struct DrawnRows {
    indices: Vec<usize>,
    visible: Range<usize>,
}

impl DrawnRows {
    fn built_range(&self) -> Range<usize> {
        self.indices
            .first()
            .zip(self.indices.last())
            .map_or(0..0, |(&first, &last)| first..last + 1)
    }
}

impl FrameRows {
    fn row_id(&mut self, id: ElementId, index: usize, warned: &Cell<bool>) -> ElementId {
        match self.ids.entry(id.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(index);
                id
            }
            Entry::Occupied(entry) if *entry.get() == index => id,
            Entry::Occupied(_) => {
                self.duplicate_id = true;
                if !warned.replace(true) {
                    log::warn!("duplicate row id in virtual list");
                }
                (id, format!("duplicate row {index}")).into()
            }
        }
    }
}

/// GPUI lays out the row and prepaints its content. The viewport paints the
/// prepainted row itself, so GPUI's List::paint never installs its wheel listener.
struct ListRow {
    child: Option<AnyElement>,
    frame: Rc<RefCell<FrameRows>>,
    scope: controls::Scope,
}

impl Element for ListRow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.scope.owners.borrow_mut().clear();
        self.scope.owners.borrow_mut().insert(window.current_view());
        self.scope
            .controls
            .borrow_mut()
            .rows
            .entry(self.scope.index)
            .or_default()
            .retain(|member| member.owner != window.current_view());
        let id = controls::scoped(self.scope.clone(), || {
            self.child.as_mut().unwrap().request_layout(window, cx)
        });
        let index = self.scope.index;
        self.frame.borrow_mut().measurements.push((index, id));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut child = self.child.take().unwrap();
        controls::scoped(self.scope.clone(), || child.prepaint(window, cx));
        let mut frame = self.frame.borrow_mut();
        if !frame.retrying
            && let Some(request) = window.take_autoscroll()
        {
            window.request_autoscroll(request);
            if request.top() < frame.viewport.top() || request.bottom() > frame.viewport.bottom() {
                // GPUI will discard this prepaint and lay out a new set of visible rows.
                frame.retrying = true;
                frame.measurements.clear();
                frame.elements.clear();
                frame.drawn = DrawnRows::default();
                return;
            }
        }
        let index = self.scope.index;
        if bounds.bottom() > frame.viewport.top() && bounds.top() < frame.viewport.bottom() {
            if frame.drawn.visible.is_empty() {
                frame.drawn.visible.start = index;
            }
            frame.drawn.visible.end = index + 1;
        }
        frame.drawn.indices.push(index);
        frame.elements.push(child);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

struct ListViewport {
    rows: List,
    scroll: ListScroll,
    frame: Rc<RefCell<FrameRows>>,
    drawn: Rc<RefCell<DrawnRows>>,
    reveal: Option<RevealRow>,
}

type BuildRow = dyn Fn(usize, &mut Window, &mut App) -> AnyElement;

struct RevealRow {
    index: usize,
    build_row: Box<BuildRow>,
}

impl RevealRow {
    fn apply(
        &self,
        scroll: &ListScroll,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let state = &scroll.state;
        if bounds.size.height <= Pixels::ZERO {
            return;
        }
        // TODO(list-pending-reveal): after scroll_to_end and before layout the top is past the last row. Treat it as the end of the list.
        // https://github.com/Riso-platform-factory/YARD/issues/237
        let top = state.logical_scroll_top();
        let same_width = state.viewport_bounds().size.width == bounds.size.width;
        let mut height = |index| {
            if same_width && let Some(row) = state.bounds_for_item(index) {
                return row.size.height;
            }
            (self.build_row)(index, window, cx)
                .layout_as_root(
                    size(bounds.size.width.into(), AvailableSpace::MinContent),
                    window,
                    cx,
                )
                .height
        };
        let mut target = ListOffset {
            item_ix: self.index,
            offset_in_item: Pixels::ZERO,
        };
        if scroll.follow.get().is_following()
            && Some(self.index) == state.item_count().checked_sub(1)
        {
            if height(self.index) <= bounds.size.height {
                return;
            }
            // An explicit reveal shows the start of a tall last row. Appending
            // or growing that row returns the following viewport to the tail.
            transition(&scroll.follow, state, FollowEvent::RevealTallLast);
        } else if self.index == top.item_ix && top.offset_in_item > Pixels::ZERO {
            let row = f64::from(height(self.index));
            let view = f64::from(bounds.size.height);
            let remaining = row - f64::from(top.offset_in_item);
            if row > view && view - remaining < EDGE_TOLERANCE {
                return;
            }
        } else if self.index > top.item_ix {
            let mut covered = height(self.index);
            if covered < bounds.size.height {
                while covered < bounds.size.height && target.item_ix > top.item_ix {
                    target.item_ix -= 1;
                    covered += height(target.item_ix);
                }
                target.offset_in_item = covered - bounds.size.height;
                if target.item_ix == top.item_ix && target.offset_in_item <= top.offset_in_item {
                    return;
                }
            }
        }
        if target != top {
            state.scroll_to(target);
            tracing::trace!(index = self.index, reveal = ?Reveal::Nearest, "virtual list row revealed");
        }
    }
}

impl Element for ListViewport {
    type RequestLayoutState = <List as Element>::RequestLayoutState;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.rows.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = &self.scroll.state;
        let old_width = state.viewport_bounds().size.width;
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        {
            let mut frame = self.frame.borrow_mut();
            *frame = FrameRows {
                viewport: bounds,
                duplicate_id: frame.duplicate_id,
                ..FrameRows::default()
            };
        }
        if let Some(reveal) = &self.reveal {
            reveal.apply(&self.scroll, bounds, window, cx);
            // Reveal probes don't populate GPUI's layout cache.
            self.frame.borrow_mut().measurements.clear();
        }
        self.rows
            .prepaint(id, inspector, bounds, layout, window, cx);
        *self.drawn.borrow_mut() = std::mem::take(&mut self.frame.borrow_mut().drawn);
        {
            let mut heights = self.scroll.heights.borrow_mut();
            if old_width != bounds.size.width {
                heights.reset(state.item_count());
            }
            for (index, layout) in self.frame.borrow_mut().measurements.drain(..) {
                heights.measure(index, window.layout_bounds(layout).size.height);
            }
        }
        // A reveal or a child's autoscroll can move GPUI away from the tail during layout.
        if self.scroll.follow.get() == FollowState::Following && !state.is_following_tail() {
            transition(&self.scroll.follow, state, FollowEvent::Pause);
        }
        if self.scroll.follow.get().needs_end_check() {
            let reached_end = state
                .item_count()
                .checked_sub(1)
                .and_then(|last| state.bounds_for_item(last))
                .is_some_and(|last| f64::from(last.bottom() - bounds.bottom()) < EDGE_TOLERANCE);
            transition(
                &self.scroll.follow,
                state,
                if reached_end {
                    FollowEvent::ReachedEnd
                } else {
                    FollowEvent::CheckEnd(false)
                },
            );
        }
        if self.scroll.follow.get().is_following() != self.scroll.reported_following {
            defer_follow_update(self.scroll.entity.clone(), cx);
        }
        let entity = self.scroll.entity.clone();
        let warning_frame = self.frame.borrow().control_warning.clone();
        window.defer(cx, move |window, cx| {
            // Fails only when the view or window has gone.
            entity
                .update(cx, |list, cx| {
                    list.reconcile_controls(window, cx, &warning_frame)
                })
                .ok();
        });
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scroll = self.scroll.clone();
        let hitbox_id = hitbox.id;
        let view = window.current_view();
        // Register before painting the rows so nested controls handle the event first.
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox_id.should_handle_scroll(window) {
                return;
            }
            let delta = event.delta.pixel_delta(window.line_height());
            if delta.y != Pixels::ZERO
                && delta.y.abs() >= delta.x.abs()
                && scroll.wheel(delta.y, view, cx)
            {
                tracing::trace!("virtual list wheel");
                cx.stop_propagation();
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut frame = self.frame.borrow_mut();
            if std::mem::take(&mut frame.duplicate_id) {
                tracing::warn!("duplicate row id in virtual list");
            }
            if let Some(entity) = self.scroll.entity.upgrade() {
                entity
                    .read(cx)
                    .warn_duplicate_controls(false, &frame.control_warning);
            }
            for row in &mut frame.elements {
                row.paint(window, cx);
            }
        });
    }
}
