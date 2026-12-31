//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{
    Along, AnyElement, App, Axis, Bounds, Div, Element, ElementId, Empty, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ListSizingBehavior, Overflow,
    ParentElement, Pixels, Point, RenderOnce, ScrollEvent, ScrollHandle, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, UniformListDecoration,
    UniformListScrollHandle, Window, div, uniform_list,
};
use std::ops::Range;
use ui::{ScrollableHandle, Scrollbars, WithScrollbar};

type Rows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

/// How a change to the active row affects the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reveal {
    /// Leave the viewport where it is.
    Keep,
    /// Scroll just enough to show the row, aligning oversized rows at the top.
    Nearest,
}

/// A keyboard menu needs the revealed row's bounds before the next layout pass.
pub(crate) fn reveal_row_bounds(
    list: &UniformListScrollHandle,
    row: usize,
    count: usize,
    height: Pixels,
) -> Bounds<Pixels> {
    let mut state = list.0.borrow_mut();
    state.deferred_scroll_to_item = None;
    let scroll = &state.base_handle;
    let viewport = scroll.bounds();
    let offset = scroll.offset();
    let start = height * row;
    let target = reveal_offset(
        -offset.y,
        viewport.size.height,
        height * count,
        start,
        height,
    );
    scroll.set_offset(gpui::point(offset.x, -target));
    Bounds::new(
        gpui::point(viewport.left(), viewport.top() + start - target),
        gpui::size(viewport.size.width, height),
    )
}

pub(crate) fn reveal_offset(
    current: Pixels,
    viewport: Pixels,
    total: Pixels,
    start: Pixels,
    width: Pixels,
) -> Pixels {
    let end = start + width;
    let target = if width >= viewport || start < current {
        start
    } else if end > current + viewport {
        end - viewport
    } else {
        current
    };
    target.clamp(Pixels::ZERO, (total - viewport).max(Pixels::ZERO))
}

pub(crate) struct UniformAnchor<Id> {
    id: Option<Id>,
    inset: Pixels,
}

impl<Id> UniformAnchor<Id> {
    pub fn capture(
        scroll: &UniformListScrollHandle,
        id_at: impl FnOnce(usize) -> Option<Id>,
    ) -> Self {
        let (index, inset) = scroll.0.borrow().base_handle.logical_scroll_top();
        Self {
            id: id_at(index),
            inset,
        }
    }

    pub fn restore(
        self,
        scroll: &UniformListScrollHandle,
        count: usize,
        index_of: impl FnOnce(Id) -> Option<usize>,
    ) {
        let mut state = scroll.0.borrow_mut();
        if count == 0 {
            state.deferred_scroll_to_item = None;
            state.base_handle.set_offset(Point::default());
            return;
        }
        // TODO(list-pending-reveal): a reveal queued before a reordering snapshot keeps its raw index. Resolve it by the active row's id.
        // https://github.com/Riso-platform-factory/YARD/issues/237
        if let Some(request) = &mut state.deferred_scroll_to_item {
            request.item_index = request.item_index.min(count - 1);
        }
        let handle = &state.base_handle;
        let Some(row) = handle.bounds_for_item(0) else {
            return;
        };
        let height = row.size.height;
        let mut offset = handle.offset();
        let y = self
            .id
            .and_then(index_of)
            .map_or(offset.y, |index| self.inset - height * index);
        let max = (height * count - handle.bounds().size.height).max(Pixels::ZERO);
        offset.y = y.clamp(-max, Pixels::ZERO);
        handle.set_offset(offset);
    }
}

/// The axes enabled in a scroll area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAxes {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

pub(crate) fn scrollbars<H: ScrollableHandle>(
    axes: ScrollAxes,
    id: impl Into<ElementId>,
    handle: &H,
) -> Scrollbars<H> {
    let axes = match axes {
        ScrollAxes::Vertical => ui::ScrollAxes::Vertical,
        ScrollAxes::Horizontal => ui::ScrollAxes::Horizontal,
        ScrollAxes::Both => ui::ScrollAxes::Both,
    };
    Scrollbars::new(axes)
        .id(id)
        .tracked_scroll_handle(handle)
        .notify_content()
}

pub(crate) fn scroll_wheel_step(
    event: &ScrollEvent,
    window: &Window,
    horizontal: Option<&ScrollHandle>,
    vertical: Option<&ScrollHandle>,
) -> Option<Axis> {
    let delta = event.delta.pixel_delta(window.line_height());
    let (axis, handle) = if delta.x.abs() > delta.y.abs() {
        (Axis::Horizontal, horizontal?)
    } else {
        (Axis::Vertical, vertical?)
    };
    let offset = handle.offset();
    let next = offset.apply_along(axis, |current| {
        (current + delta.along(axis)).clamp(-handle.max_offset().along(axis), Pixels::ZERO)
    });
    if next == offset {
        return None;
    }
    handle.set_offset(next);
    Some(axis)
}

/// A scroll container with Zed's scrollbars. Scrolls vertically by default.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    handle: ScrollHandle,
    axes: ScrollAxes,
    base: Div,
    children: Vec<AnyElement>,
}

impl ScrollArea {
    pub fn new(id: impl Into<ElementId>, handle: &ScrollHandle) -> Self {
        Self {
            id: id.into(),
            handle: handle.clone(),
            axes: ScrollAxes::default(),
            base: div(),
            children: Vec::new(),
        }
    }

    pub fn axes(mut self, axes: ScrollAxes) -> Self {
        self.axes = axes;
        self
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Zed initializes the visible axes when it creates the keyed scrollbar state.
        let scrollbar_id = match self.axes {
            ScrollAxes::Vertical => "vertical-scrollbar",
            ScrollAxes::Horizontal => "horizontal-scrollbar",
            ScrollAxes::Both => "both-scrollbars",
        };
        let scrollbar = scrollbars(self.axes, (self.id.clone(), scrollbar_id), &self.handle);
        let horizontal = matches!(self.axes, ScrollAxes::Horizontal | ScrollAxes::Both);
        let vertical = matches!(self.axes, ScrollAxes::Vertical | ScrollAxes::Both);
        let offset = self.handle.offset();
        let mut next = offset;
        if !horizontal {
            next.x = Pixels::ZERO;
        }
        if !vertical {
            next.y = Pixels::ZERO;
        }
        if next != offset {
            self.handle.set_offset(next);
        }
        let view = window.current_view();
        let handle = self.handle;
        // Keep the viewport and its children's identities stable when the scrollbar changes.
        let base = self.base.id((self.id.clone(), "scroll-area"));
        let mut viewport = div()
            .id(self.id)
            .size_full()
            .track_scroll(&handle)
            .children(self.children)
            .on_scroll(move |event, window, cx| {
                if let Some(axis) = scroll_wheel_step(
                    event,
                    window,
                    horizontal.then_some(&handle),
                    vertical.then_some(&handle),
                ) {
                    tracing::trace!(?axis, "scroll area wheel");
                    cx.notify(view);
                    cx.stop_propagation();
                }
            });
        if horizontal {
            viewport = viewport.overflow_x_scroll();
        }
        if vertical {
            viewport = viewport.overflow_y_scroll();
        }
        base.overflow_hidden()
            .child(ScrollViewport(viewport))
            .custom_scrollbars(scrollbar, window, cx)
    }
}

struct ScrollViewport(Stateful<Div>);

impl Element for ScrollViewport {
    type RequestLayoutState = <Div as Element>::RequestLayoutState;
    type PrepaintState = <Div as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.0.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Prepaint records the scrollable axes for ScrollHandle::scroll_to_item.
        // Paint uses hidden overflow on those axes to suppress GPUI's wheel handler.
        let overflow = self.0.style().overflow.clone();
        self.0.style().overflow.x = overflow.x.map(|_| Overflow::Hidden);
        self.0.style().overflow.y = overflow.y.map(|_| Overflow::Hidden);
        self.0.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
        self.0.style().overflow = overflow;
    }
}

struct RowsTrace {
    id: ElementId,
}

impl UniformListDecoration for RowsTrace {
    fn compute(
        &self,
        visible_range: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        tracing::trace!(
            id = %self.id,
            first = visible_range.start,
            count = visible_range.len(),
            "rows drawn",
        );
        Empty.into_any_element()
    }
}

/// A virtualized vertical list of uniform-height rows with Zed's scrollbar.
#[derive(IntoElement)]
pub struct ScrollList {
    id: ElementId,
    count: usize,
    handle: UniformListScrollHandle,
    rows: Rows,
    base: Div,
}

impl ScrollList {
    pub fn new(
        id: impl Into<ElementId>,
        count: usize,
        handle: &UniformListScrollHandle,
        rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            count,
            handle: handle.clone(),
            rows: Box::new(rows),
            base: div(),
        }
    }
}

impl Styled for ScrollList {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for ScrollList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scrollbar = scrollbars(
            ScrollAxes::Vertical,
            (self.id.clone(), "scrollbar"),
            &self.handle,
        );
        self.base
            .overflow_hidden()
            .child(
                uniform_list(self.id.clone(), self.count, self.rows)
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .size_full()
                    .track_scroll(&self.handle)
                    .with_decoration(RowsTrace { id: self.id }),
            )
            .custom_scrollbars(scrollbar, window, cx)
    }
}
