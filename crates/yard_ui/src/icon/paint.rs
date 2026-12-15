use crate::{IconId, IconSize, TextColor};
use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, Hitbox, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, Pixels, Visibility, Window,
};
use std::fmt::Debug;

/// Adds logging to the same paint step that presents the resolved shape.
pub(super) struct IconSvg<E> {
    pub(super) svg: E,
    pub(super) id: IconId,
    pub(super) appearance: Option<(IconSize, TextColor)>,
    #[cfg(feature = "test-support")]
    pub(super) bytes: &'static [u8],
}

impl<E: Element<PrepaintState = Option<Hitbox>> + InteractiveElement> IntoElement for IconSvg<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Element<PrepaintState = Option<Hitbox>> + InteractiveElement> Element for IconSvg<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.svg)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.svg.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.svg.request_layout(id, inspector, window, cx)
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
        self.svg.prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if crate::forced_colors_active(cx) {
            self.svg.interactivity().base_style.text.color = Some(
                if matches!(self.appearance, Some((_, TextColor::Disabled))) {
                    TextColor::Disabled.hsla(cx)
                } else {
                    window.text_style().color
                },
            );
        }
        if cfg!(feature = "test-support") || tracing::enabled!(tracing::Level::TRACE) {
            let style = self
                .svg
                .interactivity()
                .compute_style(id, prepaint.as_ref(), window, cx);
            if style.visibility != Visibility::Hidden
                && let Some(color) = style.text.color
            {
                let size = bounds.size.width;
                let (size_field, color_field): (&dyn Debug, &dyn Debug) = match &self.appearance {
                    Some((size, color)) => (size, color),
                    None => (&size, &color),
                };
                let color_field: &dyn Debug = if crate::forced_colors_active(cx) {
                    &"system"
                } else {
                    color_field
                };
                tracing::trace!(
                    parent: None,
                    id = %self.id,
                    size = ?size_field,
                    color = ?color_field,
                    "rendering icon",
                );
                #[cfg(feature = "test-support")]
                super::draw_record::record(
                    cx,
                    super::IconDraw {
                        id: self.id.clone(),
                        bytes: self.bytes,
                        size,
                        color,
                    },
                );
            }
        }
        self.svg
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}
