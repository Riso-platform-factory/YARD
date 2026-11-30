//! Adapts Zed's `workspace` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Toolbar, h_flex};
use gpui::{
    AnyElement, App, Decorations, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, prelude::FluentBuilder,
    px,
};
use theme::{ActiveTheme, CLIENT_SIDE_DECORATION_ROUNDING};
use ui::DynamicSpacing;

/// A status bar with ordered left and right item groups.
#[derive(IntoElement)]
pub struct StatusBar {
    id: ElementId,
    label: Option<SharedString>,
    window_edges: [bool; 2],
    left: Vec<AnyElement>,
    right: Vec<AnyElement>,
}

impl StatusBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            window_edges: [true; 2],
            left: Vec::new(),
            right: Vec::new(),
        }
    }

    pub fn left(mut self, child: impl IntoElement) -> Self {
        self.left.push(child.into_any_element());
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
        let bar = h_flex()
            .id(self.id)
            .when_some(self.label, |bar, label| bar.aria_label(label))
            .w_full()
            .flex_none()
            .justify_between()
            .gap(DynamicSpacing::Base08.rems(cx))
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
            })
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .overflow_x_hidden()
                    .children(self.left),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .overflow_x_hidden()
                    .children(self.right),
            );
        Toolbar::navigation(bar)
    }
}
