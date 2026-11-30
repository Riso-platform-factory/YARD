use super::*;
use gpui::{AnyElement, AvailableSpace, ContentMask, Style, relative, size};

/// How far a horizontal workbench bar extends on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// The bar reaches the window edge and stops the flank on this side.
    Full,
    /// The flank continues past the bar on this side.
    Inset,
}

/// The span of a bar on the left and right sides of the workbench.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarSpan {
    left: Span,
    right: Span,
}

impl BarSpan {
    pub const fn new(left: Span, right: Span) -> Self {
        Self { left, right }
    }

    pub const fn both(span: Span) -> Self {
        Self::new(span, span)
    }

    fn crosses(self, other: Self) -> bool {
        self.left != self.right && self.left == other.right && self.right == other.left
    }
}

/// Developer-selected spans for the workbench's horizontal bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrangement {
    title_bar: BarSpan,
    status_bar: BarSpan,
    panel: BarSpan,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self {
            title_bar: BarSpan::both(Span::Full),
            status_bar: BarSpan::both(Span::Full),
            panel: BarSpan::both(Span::Inset),
        }
    }
}

impl Arrangement {
    pub fn title_bar(mut self, span: BarSpan) -> Self {
        self.title_bar = span;
        self
    }

    pub fn status_bar(mut self, span: BarSpan) -> Self {
        self.status_bar = span;
        self
    }

    pub fn panel(mut self, span: BarSpan) -> Self {
        self.panel = span;
        self
    }

    pub(super) fn refusal(self) -> Option<&'static str> {
        use Span::{Full, Inset};
        if self.title_bar.crosses(self.status_bar) {
            return Some("title bar and status bar cross on the left and right sides");
        }
        // TODO(workbench-arrangement): support inset titles with native chrome in part B.
        match (self.title_bar.left, self.title_bar.right) {
            (Inset, Inset) => return Some("title bar is inset on the left and right sides"),
            (Inset, Full) => return Some("title bar is inset on the left side"),
            (Full, Inset) => return Some("title bar is inset on the right side"),
            (Full, Full) => {}
        }
        if self.panel.crosses(self.status_bar) {
            return Some("panel and status bar cross on the left and right sides");
        }
        match (
            self.panel.left == Full && self.status_bar.left == Inset,
            self.panel.right == Full && self.status_bar.right == Inset,
        ) {
            (true, true) => Some("panel spans past the status bar on the left and right sides"),
            (true, false) => Some("panel spans past the status bar on the left side"),
            (false, true) => Some("panel spans past the status bar on the right side"),
            (false, false) => None,
        }
    }
}

pub(in crate::shell) fn custom_arrangement(cx: &App) -> Option<Arrangement> {
    let state = try_window_state(cx)?;
    let state = state.borrow();
    let arrangement = state.workbench?;
    if arrangement == Arrangement::default()
        || state.zoomed.as_ref().is_some_and(|node| {
            state.views.borrow().contains_key(node)
                && !anchor_is_empty(&state, node, Emptiness::Ask, cx)
        })
    {
        return None;
    }
    Some(arrangement)
}

#[derive(Clone, Copy)]
pub(in crate::shell) struct ArrangementBounds {
    left_end: Pixels,
    right_end: Pixels,
    panel_left: Pixels,
    panel_right: Pixels,
}

impl ArrangementBounds {
    pub(in crate::shell) fn cross_insets(self, node: &NodeId) -> (Pixels, Pixels) {
        let zero = Pixels::ZERO;
        match node.as_str() {
            ACTIVITY | PRIMARY => (zero, self.left_end),
            SECONDARY => (zero, self.right_end),
            PANEL => (-self.panel_left, -self.panel_right),
            _ => (zero, zero),
        }
    }
}

/// Measures the status bar, then draws the logical body with adjusted cross-axis
/// bounds for the flanks and panel. The splits still own their sizes and sashes.
pub(in crate::shell) struct ArrangedBody {
    pub(in crate::shell) arrangement: Arrangement,
    pub(in crate::shell) body: AnyElement,
    pub(in crate::shell) status: AnyElement,
}

impl IntoElement for ArrangedBody {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ArrangedBody {
    type RequestLayoutState = ();
    type PrepaintState = Option<ContentMask<Pixels>>;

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
        let style = Style {
            flex_grow: 1.,
            flex_basis: relative(0.).into(),
            size: size(relative(1.).into(), gpui::Length::Auto),
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let _scope = window_context(window, cx);
        let state = window_state(cx);
        let splits = state.borrow().splits.clone();
        let split = |id, cx: &App| {
            splits
                .iter()
                .filter_map(WeakEntity::upgrade)
                .find(|split| split.read(cx).node.as_str() == id)
        };
        let width = bounds.size.width;
        let zero = Pixels::ZERO;
        let (left, center_end) = split(FRAME, cx).map_or((zero, width), |split| {
            split.update(cx, |split, cx| {
                split.prepare(window, cx);
                split
                    .shown_nodes
                    .iter()
                    .position(|node| node.as_str() == CENTER)
                    .map_or((zero, width), |index| {
                        let cuts = yard_ui::part_axis_cuts(&split.shown_shares.borrow(), width);
                        (cuts[index], cuts[index + 1])
                    })
            })
        });
        let status_left = match self.arrangement.status_bar.left {
            Span::Full => zero,
            Span::Inset => left.min(width),
        };
        let status_right = match self.arrangement.status_bar.right {
            Span::Full => width,
            Span::Inset => center_end.min(width),
        };
        let status_width = status_right - status_left;
        let status_size = self.status.layout_as_root(
            size(
                AvailableSpace::Definite(status_width),
                AvailableSpace::MaxContent,
            ),
            window,
            cx,
        );
        let height = (bounds.size.height - status_size.height).max(zero);
        let panel_top = split(CENTER, cx).map_or(height, |split| {
            split.update(cx, |split, cx| {
                split.prepare(window, cx);
                split
                    .shown_nodes
                    .iter()
                    .position(|node| node.as_str() == PANEL)
                    .filter(|&index| !split.shown_shares.borrow()[index].collapsed)
                    .map_or(height, |index| {
                        yard_ui::part_axis_cuts(&split.shown_shares.borrow(), height)[index]
                    })
            })
        });
        let flank_end = |status, panel| match (status, panel) {
            (Span::Inset, _) => -status_size.height,
            (Span::Full, Span::Full) => height - panel_top,
            (Span::Full, Span::Inset) => zero,
        };
        let arrangement_bounds = ArrangementBounds {
            left_end: flank_end(
                self.arrangement.status_bar.left,
                self.arrangement.panel.left,
            ),
            right_end: flank_end(
                self.arrangement.status_bar.right,
                self.arrangement.panel.right,
            ),
            panel_left: if self.arrangement.panel.left == Span::Full {
                left
            } else {
                zero
            },
            panel_right: if self.arrangement.panel.right == Span::Full {
                width - center_end
            } else {
                zero
            },
        };
        let previous = state
            .borrow()
            .arrangement_bounds
            .replace(Some(arrangement_bounds));
        self.body
            .prepaint_as_root(bounds.origin, size(width, height).into(), window, cx);
        state.borrow().arrangement_bounds.set(previous);
        let status_origin = bounds.origin + gpui::point(status_left, height);
        let mask =
            (self.arrangement.status_bar != BarSpan::both(Span::Full)).then_some(ContentMask {
                bounds: Bounds {
                    origin: status_origin,
                    size: size(status_width, status_size.height),
                },
            });
        window.with_content_mask(mask, |window| {
            self.status.prepaint_at(status_origin, window, cx);
        });
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.body.paint(window, cx);
        window.with_content_mask(*mask, |window| self.status.paint(window, cx));
    }
}
