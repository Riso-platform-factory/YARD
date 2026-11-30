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

    /// Whether this is a valid arrangement that requests an inset title bar.
    pub fn has_inset_title(self) -> bool {
        self.title_bar != BarSpan::both(Span::Full) && self.refusal().is_none()
    }

    pub(super) fn refusal(self) -> Option<&'static str> {
        use Span::{Full, Inset};
        if self.title_bar.crosses(self.status_bar) {
            return Some("title bar and status bar cross on the left and right sides");
        }
        if self.title_bar.crosses(self.panel) {
            return Some("title bar and panel cross on the left and right sides");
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
    pub(in crate::shell) title_strips: [Pixels; 2],
    pub(in crate::shell) status_edges: [bool; 2],
    title_height: Pixels,
    left_end: Pixels,
    right_end: Pixels,
    panel_left: Pixels,
    panel_right: Pixels,
}

impl ArrangementBounds {
    pub(in crate::shell) fn flank_header(self, node: &NodeId) -> Pixels {
        let width = match node.as_str() {
            ACTIVITY | PRIMARY => self.title_strips[0],
            SECONDARY => self.title_strips[1],
            _ => Pixels::ZERO,
        };
        if width > Pixels::ZERO {
            self.title_height
        } else {
            Pixels::ZERO
        }
    }

    pub(in crate::shell) fn cross_insets(self, node: &NodeId) -> (Pixels, Pixels) {
        let zero = Pixels::ZERO;
        match node.as_str() {
            ACTIVITY | PRIMARY => (-self.flank_header(node), self.left_end),
            SECONDARY => (-self.flank_header(node), self.right_end),
            PANEL => (-self.panel_left, -self.panel_right),
            _ => (zero, zero),
        }
    }
}

/// Measures the title and status bars, then draws the body with adjusted cross-axis
/// bounds for the flanks and panel. The splits still own their sizes and sashes.
pub(in crate::shell) struct ArrangedFrame {
    pub(in crate::shell) arrangement: Arrangement,
    pub(in crate::shell) title: AnyElement,
    pub(in crate::shell) body: AnyElement,
    pub(in crate::shell) status: AnyElement,
}

pub(in crate::shell) struct ArrangedChrome {
    status_mask: Option<ContentMask<Pixels>>,
}

impl IntoElement for ArrangedFrame {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ArrangedFrame {
    type RequestLayoutState = ();
    type PrepaintState = ArrangedChrome;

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
        let cuts = |span: BarSpan| {
            let start = if span.left == Span::Inset {
                left.min(width)
            } else {
                zero
            };
            let end = if span.right == Span::Inset {
                center_end.min(width)
            } else {
                width
            };
            (start, end)
        };
        let footprint = yard_ui::caption_footprint(window, cx);
        let requested_left =
            self.arrangement.title_bar.left == Span::Inset && left > zero && left >= footprint[0];
        let right_width = width - center_end;
        let requested_right = self.arrangement.title_bar.right == Span::Inset
            && right_width > zero
            && right_width >= footprint[1];
        // Try retaining both strips first. Each caption must fit either wholly
        // in its strip or wholly in the remaining title band.
        let title_strips = [
            [requested_left, requested_right],
            [requested_left, false],
            [false, requested_right],
        ]
        .into_iter()
        .find_map(|[left_strip, right_strip]| {
            let strips = [
                if left_strip { left } else { zero },
                if right_strip { right_width } else { zero },
            ];
            let title_width = width - strips[0] - strips[1];
            let reserved = if left_strip { zero } else { footprint[0] }
                + if right_strip { zero } else { footprint[1] };
            (title_width > zero && title_width >= reserved).then_some(strips)
        })
        .unwrap_or([zero; 2]);
        let [title_left, title_right_strip] = title_strips;
        let (status_left, status_right) = cuts(self.arrangement.status_bar);
        let title_width = width - title_left - title_right_strip;
        let status_width = status_right - status_left;
        state.borrow().inset_title.set(title_strips != [zero; 2]);
        let status_edges = if title_strips == [zero; 2] {
            [true; 2]
        } else {
            [status_left == zero, status_right == width]
        };
        let mut arrangement_bounds = ArrangementBounds {
            title_strips,
            status_edges,
            title_height: zero,
            left_end: zero,
            right_end: zero,
            panel_left: zero,
            panel_right: zero,
        };
        let previous = state
            .borrow()
            .arrangement_bounds
            .replace(Some(arrangement_bounds));
        let bar_space = |width| size(AvailableSpace::Definite(width), AvailableSpace::MaxContent);
        let title_size = self
            .title
            .layout_as_root(bar_space(title_width), window, cx);
        let status_size = self
            .status
            .layout_as_root(bar_space(status_width), window, cx);
        let height = (bounds.size.height - title_size.height - status_size.height).max(zero);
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
        arrangement_bounds = ArrangementBounds {
            title_height: title_size.height,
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
            ..arrangement_bounds
        };
        state
            .borrow()
            .arrangement_bounds
            .set(Some(arrangement_bounds));
        self.body.prepaint_as_root(
            bounds.origin + gpui::point(zero, title_size.height),
            size(width, height).into(),
            window,
            cx,
        );
        let title_origin = bounds.origin + gpui::point(title_left, zero);
        self.title.prepaint_at(title_origin, window, cx);
        state.borrow().arrangement_bounds.set(previous);
        let status_origin = bounds.origin + gpui::point(status_left, title_size.height + height);
        let status_mask =
            (self.arrangement.status_bar != BarSpan::both(Span::Full)).then_some(ContentMask {
                bounds: Bounds {
                    origin: status_origin,
                    size: size(status_width, status_size.height),
                },
            });
        window.with_content_mask(status_mask, |window| {
            self.status.prepaint_at(status_origin, window, cx);
        });
        ArrangedChrome { status_mask }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        chrome: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.body.paint(window, cx);
        self.title.paint(window, cx);
        window.with_content_mask(chrome.status_mask, |window| self.status.paint(window, cx));
    }
}
