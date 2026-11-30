//! Adapts Zed's `workspace` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Toolbar, h_flex};
use gpui::{
    AlignItems, AnyElement, App, Bounds, Decorations, Display, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, Length, ParentElement, Pixels,
    Rems, RenderOnce, SharedString, StatefulInteractiveElement, Style, Styled, Window, point,
    prelude::FluentBuilder, px, relative, size,
};
use theme::{ActiveTheme, CLIENT_SIDE_DECORATION_ROUNDING};
use ui::DynamicSpacing;

/// A status bar with ordered left, center, and right item groups.
#[derive(IntoElement)]
pub struct StatusBar {
    id: ElementId,
    label: Option<SharedString>,
    window_edges: [bool; 2],
    left: Vec<AnyElement>,
    center: Vec<AnyElement>,
    right: Vec<AnyElement>,
}

impl StatusBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            window_edges: [true; 2],
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
        }
    }

    pub fn left(mut self, child: impl IntoElement) -> Self {
        self.left.push(child.into_any_element());
        self
    }

    pub fn center(mut self, child: impl IntoElement) -> Self {
        self.center.push(child.into_any_element());
        self
    }

    pub fn right(mut self, child: impl IntoElement) -> Self {
        self.right.push(child.into_any_element());
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn window_edges(mut self, edges: [bool; 2]) -> Self {
        self.window_edges = edges;
        self
    }
}

impl RenderOnce for StatusBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let background = cx.theme().colors().status_bar_background;
        let [left_edge, right_edge] = self.window_edges;
        let gap = DynamicSpacing::Base08.rems(cx);
        let bar = h_flex()
            .id(self.id)
            .when_some(self.label, |bar, label| bar.aria_label(label))
            .w_full()
            .flex_none()
            .justify_between()
            .gap(gap)
            .p(DynamicSpacing::Base04.rems(cx))
            .bg(background)
            .map(|bar| match window.window_decorations() {
                Decorations::Server => bar,
                Decorations::Client { tiling } => bar
                    .when(right_edge && !(tiling.bottom || tiling.right), |bar| {
                        bar.rounded_br(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    .when(left_edge && !(tiling.bottom || tiling.left), |bar| {
                        bar.rounded_bl(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    // The bar covers the frame's border, so that the rounded
                    // corners leave no gap.
                    .mb(px(-1.))
                    .mt({
                        // On Wayland at a fractional scale, a 1px gap shows
                        // above the bar; a negative margin closes it, as in Zed.
                        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                        let needs_gap_fix =
                            gpui::guess_compositor() == "Wayland" && window.scale_factor() != 1.0;
                        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                        let needs_gap_fix = false;
                        if needs_gap_fix { px(-1.) } else { px(0.) }
                    })
                    .border_b(px(1.))
                    .border_color(background),
            });
        let left = h_flex()
            .gap_1()
            .min_w_0()
            .overflow_x_hidden()
            .children(self.left);
        let right = h_flex()
            .flex_shrink_0()
            .gap_1()
            .overflow_x_hidden()
            .children(self.right);
        let bar = if self.center.is_empty() {
            bar.child(left).child(right)
        } else {
            let center = h_flex()
                .gap_1()
                .min_w_0()
                .overflow_x_hidden()
                .children(self.center);
            bar.child(CenteredSlots {
                gap,
                slots: [left, center, right].map(IntoElement::into_any_element),
            })
        };
        Toolbar::navigation(bar)
    }
}

struct CenteredSlots {
    gap: Rems,
    slots: [AnyElement; 3],
}

impl IntoElement for CenteredSlots {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for CenteredSlots {
    type RequestLayoutState = (LayoutId, LayoutId);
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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let [left, center, right] = self
            .slots
            .each_mut()
            .map(|slot| slot.request_layout(window, cx));
        // Let the left and center contract to fit without shrinking the right.
        let room = window.request_layout(
            Style {
                display: Display::Flex,
                align_items: Some(AlignItems::Center),
                flex_grow: 1.,
                min_size: size(px(0.).into(), Length::Auto),
                ..Style::default()
            },
            [center],
            cx,
        );
        let row = window.request_layout(
            Style {
                display: Display::Flex,
                align_items: Some(AlignItems::Center),
                size: size(relative(1.).into(), Length::Auto),
                gap: size(self.gap.into(), px(0.).into()),
                ..Style::default()
            },
            [left, room, right],
            cx,
        );
        (row, (center, room))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (center, room): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let room = window.layout_bounds(*room);
        let center = window.layout_bounds(*center);
        // Give the center equal space on both sides when their items fit.
        let x = (bounds.center().x - center.size.width / 2.)
            .min(room.right() - center.size.width)
            .max(room.left());
        let [left, middle, right] = &mut self.slots;
        left.prepaint(window, cx);
        window.with_element_offset(point(x - center.left(), px(0.)), |window| {
            middle.prepaint(window, cx);
        });
        right.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for slot in &mut self.slots {
            slot.paint(window, cx);
        }
    }
}
