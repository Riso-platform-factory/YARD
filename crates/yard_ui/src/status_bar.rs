//! Adapts Zed's `workspace` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Toolbar, h_flex};
use gpui::{
    AlignItems, AnyElement, App, Bounds, Decorations, Display, Div, Element, ElementId,
    FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId,
    Length, ParentElement, Pixels, Rems, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, Style, Styled, Window, div, point, prelude::FluentBuilder, px,
    relative, size,
};
use theme::{ActiveTheme, CLIENT_SIDE_DECORATION_ROUNDING};
use ui::DynamicSpacing;

/// A status bar with ordered left, center, and right item groups.
#[derive(IntoElement)]
pub struct StatusBar {
    id: ElementId,
    label: Option<SharedString>,
    groups: Option<[Pixels; 2]>,
    left: Vec<AnyElement>,
    center: Vec<AnyElement>,
    right: Vec<AnyElement>,
    zone: Option<AnyElement>,
}

impl StatusBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            groups: None,
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
            zone: None,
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

    /// Fills the middle with `zone`, in place of the center children.
    pub fn zone(mut self, zone: impl IntoElement) -> Self {
        self.zone = Some(zone.into_any_element());
        self
    }

    /// Draws the three window-bar groups with the given joined segment widths.
    pub fn window_groups(mut self, widths: [Pixels; 2]) -> Self {
        self.groups = Some(widths);
        self
    }
}

impl RenderOnce for StatusBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let background = cx.theme().colors().status_bar_background;
        let gap = DynamicSpacing::Base08.rems(cx);
        let bar = h_flex()
            .id(self.id)
            .when_some(self.label, |bar, label| bar.aria_label(label))
            .w_full()
            .flex_none()
            .justify_between()
            .when(self.groups.is_some(), |bar| bar.items_stretch())
            .when(self.groups.is_none(), |bar| {
                bar.gap(gap).p(DynamicSpacing::Base04.rems(cx))
            })
            .bg(background)
            .map(|bar| match window.window_decorations() {
                Decorations::Server => bar,
                Decorations::Client { tiling } => bar
                    .when(!(tiling.bottom || tiling.right), |bar| {
                        bar.rounded_br(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    .when(!(tiling.bottom || tiling.left), |bar| {
                        bar.rounded_bl(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    // The bar covers the frame's border, so that the rounded
                    // corners leave no gap.
                    // ui-rules: overlap the adjacent 1 px border
                    .mb(px(-1.))
                    .mt({
                        // On Wayland at a fractional scale, a 1px gap shows
                        // above the bar; a negative margin closes it, as in Zed.
                        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                        let needs_gap_fix =
                            gpui::guess_compositor() == "Wayland" && window.scale_factor() != 1.0;
                        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                        let needs_gap_fix = false;
                        // ui-rules: overlap the adjacent 1 px border
                        if needs_gap_fix { px(-1.) } else { Pixels::ZERO }
                    })
                    .border_b_1()
                    .border_color(background),
            });
        if let Some([left, right]) = self.groups {
            let padding = DynamicSpacing::Base04.rems(cx);
            let items = |children: Vec<AnyElement>| h_flex().min_w_0().gap_1().children(children);
            return Toolbar::navigation(
                bar.child(
                    window_bar_group("yard-status-left", left, true, cx)
                        .p(padding)
                        .child(items(self.left)),
                )
                .child(
                    window_bar_group("yard-status-middle", Pixels::ZERO, true, cx)
                        .flex_1()
                        .py(padding)
                        .justify_center()
                        .map(|group| match self.zone {
                            Some(zone) => group.child(zone),
                            None => group.child(items(self.center)),
                        }),
                )
                .child(
                    window_bar_group("yard-status-right", right, false, cx)
                        .flex_shrink_0()
                        .justify_end()
                        .p(padding)
                        .child(items(self.right)),
                ),
            );
        }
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
        let mut center = self.center;
        center.extend(self.zone);
        let bar = if center.is_empty() {
            bar.child(left).child(right)
        } else {
            let center = h_flex()
                .gap_1()
                .min_w_0()
                .overflow_x_hidden()
                .children(center);
            bar.child(CenteredSlots {
                gap,
                slots: [left, center, right].map(IntoElement::into_any_element),
            })
        };
        Toolbar::navigation(bar)
    }
}

/// A control drawn in a window bar. It tracks its focus handle, shows the
/// focus ring under keyboard focus, and joins the arrow keys of the toolbar
/// that holds it.
#[derive(IntoElement)]
pub struct BarItem {
    element: Stateful<Div>,
    focus: FocusHandle,
    enabled: bool,
    record_accessibility: bool,
}

impl BarItem {
    pub fn new(element: Stateful<Div>, focus: FocusHandle) -> Self {
        Self {
            element,
            focus,
            enabled: true,
            record_accessibility: false,
        }
    }

    /// Records this control in headless accessibility snapshots.
    pub fn record_accessibility(mut self, record: bool) -> Self {
        self.record_accessibility = record;
        self
    }

    /// Whether the control is a tab stop and an arrow-key stop.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

impl RenderOnce for BarItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (focus, toolbar) =
            crate::toolbar::toolbar_control(self.focus, self.enabled, window, cx);
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        let element = self
            .element
            .track_focus(&focus)
            .when(ring, |element| element.child(crate::button::focus_ring(cx)));
        let element = if self.record_accessibility {
            crate::a11y_producer::produce(element, |_, _, _, _| Vec::new()).into_any_element()
        } else {
            element.into_any_element()
        };
        toolbar.wrap(div().flex_none().child(element))
    }
}

pub(crate) fn window_bar_group(id: &'static str, width: Pixels, left: bool, cx: &App) -> gpui::Div {
    h_flex()
        .debug_selector(move || id.into())
        .min_w_0()
        .overflow_x_hidden()
        .when(width > Pixels::ZERO, |group| {
            group
                .w(width)
                .flex_none()
                .when_some(
                    crate::color("yard.side-bar-background", cx),
                    |group, color| group.bg(color),
                )
                .when_some(crate::color("yard.side-bar-border", cx), |group, color| {
                    if left {
                        group.border_r_1()
                    } else {
                        group.border_l_1()
                    }
                    .border_color(color)
                })
        })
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
                min_size: size(Pixels::ZERO.into(), Length::Auto),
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
                gap: size(self.gap.into(), Pixels::ZERO.into()),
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
        window.with_element_offset(point(x - center.left(), Pixels::ZERO), |window| {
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
