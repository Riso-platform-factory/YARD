//! Uses Zed's scrollbar at revision ddb90e5e89d346f21847281727e1644b8bb2cc37,
//! licensed GPL-3.0-or-later. Copyright Zed Industries, Inc.

mod heights;

use crate::{
    Label, ScrollAxes, Space, TextColor, color, scroll::scrollbars, theming::ui_density,
    ui_font_size,
};
use gpui::{
    AnyElement, App, Bounds, ContentMask, Context, DispatchPhase, Element, ElementId, EventEmitter,
    FollowMode, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, InteractiveElement,
    IntoElement, LayoutId, List, ListAlignment, ListOffset, ListSizingBehavior, ListState,
    ParentElement, Pixels, Point, Render, ScrollEvent, SharedString, Styled, WeakEntity, Window,
    div, list, point,
};
use heights::RowHeights;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, hash_map::Entry},
    ops::Range,
    rc::Rc,
};
use ui::{FluentBuilder, ScrollableHandle, ScrollbarElement, ScrollbarRevealPolicy, WithScrollbar};

type ItemId = dyn Fn(usize, &App) -> ElementId;
type RenderItem = dyn Fn(usize, VirtualListItemContext, &mut Window, &mut App) -> VirtualListRow;

/// The content of a row. Its height is measured from its layout.
pub struct VirtualListRow(AnyElement);

impl VirtualListRow {
    pub fn new(content: impl IntoElement) -> Self {
        Self(content.into_any_element())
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
    // TODO(virtual-list): Use the name and row context for keyboard navigation and accessibility in part C.
    _name: SharedString,
    state: ListState,
    heights: Rc<RefCell<RowHeights>>,
    drag_max: Rc<Cell<Option<f64>>>,
    item_id: Rc<ItemId>,
    render_item: Rc<RenderItem>,
    empty_text: Option<SharedString>,
    keep_at_bottom: Rc<Cell<bool>>,
    check_end_after_wheel: Rc<Cell<bool>>,
    reported_following: bool,
    scale: Option<(Pixels, Pixels, theme::UiDensity)>,
    estimate: Option<(Space, f32)>,
    warned_duplicate_id: Rc<Cell<bool>>,
}

impl EventEmitter<VirtualListEvent> for VirtualList {}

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
            _name: name.into(),
            state: ListState::new(count, ListAlignment::Top, overdraw),
            heights: Rc::new(RefCell::new(RowHeights::new(count, minimum))),
            drag_max: Rc::new(Cell::new(None)),
            item_id: Rc::new(item_id),
            render_item: Rc::new(render_item),
            empty_text: None,
            keep_at_bottom: Rc::new(Cell::new(false)),
            check_end_after_wheel: Rc::new(Cell::new(false)),
            reported_following: false,
            scale: None,
            estimate: None,
            warned_duplicate_id: Rc::new(Cell::new(false)),
        }
    }

    pub fn count(&self) -> usize {
        self.state.item_count()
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
        let _ = self.splice(count..count, added, cx);
    }

    pub fn prepend_keeping_position(&mut self, added: usize, cx: &mut Context<Self>) {
        let _ = self.splice_inner(0..0, added, true, cx);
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
        self.heights.borrow_mut().splice(range.clone(), added);
        self.state.splice(range, added);
        if count == 0 && added != 0 && !self.is_following_bottom() {
            self.state.scroll_to(ListOffset::default());
        }
        tracing::debug!("list items spliced");
        cx.notify();
        Ok(())
    }

    pub fn reset(&mut self, count: usize, cx: &mut Context<Self>) {
        let _span = tracing::info_span!("virtual-list-reset", total = count).entered();
        self.state.reset(count);
        self.heights.borrow_mut().reset(count);
        self.drag_max.set(None);
        self.check_end_after_wheel.set(false);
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
            self.heights.borrow_mut().splice(range.clone(), range.len());
            self.state.remeasure_items(range);
            cx.notify();
        }
    }

    pub fn remeasure(&mut self, cx: &mut Context<Self>) {
        self.heights.borrow_mut().reset(self.count());
        self.state.remeasure();
        cx.notify();
    }

    pub fn is_following_bottom(&self) -> bool {
        self.state.is_following_tail()
    }

    pub fn set_keep_at_bottom(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.keep_at_bottom.replace(enabled) == enabled {
            return;
        }
        self.set_following(enabled, cx);
        cx.notify();
    }

    pub fn pause_following(&mut self, cx: &mut Context<Self>) {
        self.set_following(false, cx);
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        let _span =
            tracing::info_span!("virtual-list-scroll-to-end", total = self.count()).entered();
        self.state.scroll_to_end();
        if self.keep_at_bottom.get() {
            self.set_following(true, cx);
        }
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
        self.set_following(false, cx);
        cx.notify();
    }

    fn set_following(&mut self, following: bool, cx: &mut Context<Self>) {
        self.check_end_after_wheel.set(false);
        set_follow_mode(&self.state, following);
        self.report_following(cx);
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

// GPUI can resume Tail during any layout at the end. In Normal the list can stay
// explicitly paused there until another input reaches the end.
fn set_follow_mode(state: &ListState, following: bool) {
    state.set_follow_mode(if following {
        FollowMode::Tail
    } else {
        FollowMode::Normal
    });
}

fn defer_follow_update(list: WeakEntity<VirtualList>, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = list.update(cx, |list, cx| list.report_following(cx));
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
            heights.reset(self.count());
            self.state.remeasure();
        }
        self.scale = Some(scale);
        drop(heights);

        let item_id = self.item_id.clone();
        let render_item = self.render_item.clone();
        let hover = color("ghost_element_hover", cx);
        let frame = Rc::new(RefCell::new(FrameRows::default()));
        let row_frame = frame.clone();
        let warned_duplicate_id = self.warned_duplicate_id.clone();
        let rows = list(self.state.clone(), move |index, window, cx| {
            tracing::trace!(index, "building virtual list row");
            let id = row_frame
                .borrow_mut()
                .row_id(item_id(index, cx), index, &warned_duplicate_id);
            let row = render_item(index, VirtualListItemContext::default(), window, cx);
            let child = div()
                .id(id)
                .w_full()
                .min_h(minimum)
                .when_some(hover, |row, hover| row.hover(|style| style.bg(hover)))
                .child(row.0)
                .into_any_element();
            ListRow {
                child: Some(child),
                index,
                frame: row_frame.clone(),
            }
            .into_any_element()
        })
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        let scroll = ListScroll {
            state: self.state.clone(),
            heights: self.heights.clone(),
            drag_max: self.drag_max.clone(),
            entity: cx.weak_entity(),
            keep_at_bottom: self.keep_at_bottom.clone(),
            check_end_after_wheel: self.check_end_after_wheel.clone(),
            reported_following: self.reported_following,
        };
        let mut scrollbar = scrollbars(
            ScrollAxes::Vertical,
            (self.id.clone(), "scrollbar"),
            &scroll,
        );
        if self.keep_at_bottom.get() {
            scrollbar = scrollbar.reveal_policy(ScrollbarRevealPolicy::ScrollOnly);
        }

        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .child(ListViewport {
                rows,
                scroll,
                frame,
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
    keep_at_bottom: Rc<Cell<bool>>,
    check_end_after_wheel: Rc<Cell<bool>>,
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
        let current = heights
            .offset(self.state.logical_scroll_top(), hint)
            .clamp(0., max);
        let target = (current - f64::from(f32::from(delta))).clamp(0., max);
        let moved = target != current;
        if moved {
            if target == max && delta < Pixels::ZERO {
                self.state.scroll_to_end();
            } else {
                let was_following = self.state.is_following_tail();
                self.state.scroll_to(heights.anchor(target, hint));
                if was_following {
                    set_follow_mode(&self.state, false);
                    defer_follow_update(self.entity.clone(), cx);
                }
            }
        }
        let check_end = delta < Pixels::ZERO
            && (moved || target == max)
            && self.keep_at_bottom.get()
            && !self.state.is_following_tail();
        self.check_end_after_wheel.set(check_end);
        if moved || check_end {
            cx.notify(view);
        }
        moved
    }
}

impl ScrollableHandle for ListScroll {
    fn into_scrollbar_element(element: ScrollbarElement<Self>) -> AnyElement {
        element.into_any()
    }

    fn max_offset(&self) -> Point<Pixels> {
        let heights = self.heights.borrow();
        point(Pixels::ZERO, pixels(self.scrollbar_max(&heights)))
    }

    fn set_offset(&self, point: Point<Pixels>) {
        let heights = self.heights.borrow();
        let max = self.scrollbar_max(&heights);
        if max > 0. && -point.y >= pixels(max) {
            self.state.scroll_to_end();
            set_follow_mode(&self.state, self.keep_at_bottom.get());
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
            set_follow_mode(&self.state, false);
        }
        self.check_end_after_wheel.set(false);
    }

    fn offset(&self) -> Point<Pixels> {
        let heights = self.heights.borrow();
        let max = self.scrollbar_max(&heights);
        let offset = if self.state.is_following_tail() {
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
    ids: HashMap<ElementId, usize>,
    duplicate_id: bool,
    measurements: Vec<(usize, LayoutId)>,
    visible: Vec<AnyElement>,
    viewport: Bounds<Pixels>,
    retrying: bool,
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
    index: usize,
    frame: Rc<RefCell<FrameRows>>,
}

impl IntoElement for ListRow {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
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
        let id = self.child.as_mut().unwrap().request_layout(window, cx);
        self.frame.borrow_mut().measurements.push((self.index, id));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut child = self.child.take().unwrap();
        child.prepaint(window, cx);
        let mut frame = self.frame.borrow_mut();
        if !frame.retrying
            && let Some(request) = window.take_autoscroll()
        {
            window.request_autoscroll(request);
            if request.top() < frame.viewport.top() || request.bottom() > frame.viewport.bottom() {
                // GPUI will discard this prepaint and lay out a new set of visible rows.
                frame.retrying = true;
                frame.visible.clear();
                return;
            }
        }
        frame.visible.push(child);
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
}

impl IntoElement for ListViewport {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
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
        self.rows
            .prepaint(id, inspector, bounds, layout, window, cx);
        {
            let mut heights = self.scroll.heights.borrow_mut();
            if old_width != bounds.size.width {
                heights.reset(state.item_count());
            }
            for (index, layout) in self.frame.borrow_mut().measurements.drain(..) {
                heights.measure(index, window.layout_bounds(layout).size.height);
            }
        }
        if self.scroll.check_end_after_wheel.replace(false)
            && self.scroll.keep_at_bottom.get()
            && state
                .item_count()
                .checked_sub(1)
                .and_then(|last| state.bounds_for_item(last))
                .is_some_and(|last| last.bottom() <= bounds.bottom())
        {
            set_follow_mode(state, true);
        }
        if state.is_following_tail() != self.scroll.reported_following {
            defer_follow_update(self.scroll.entity.clone(), cx);
        }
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
            for row in &mut frame.visible {
                row.paint(window, cx);
            }
        });
    }
}
