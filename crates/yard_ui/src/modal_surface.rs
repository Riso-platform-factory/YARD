//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    Role, StatefulInteractiveElement, StyleRefinement, Styled, Window,
};
use ui::StyledExt;

/// An elevated modal frame with no padding around its children.
#[derive(IntoElement)]
pub struct ModalSurface {
    base: Div,
    id: Option<ElementId>,
}

impl Default for ModalSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl ModalSurface {
    pub fn new() -> Self {
        Self {
            base: crate::v_flex(),
            id: None,
        }
    }

    /// Gives this surface a stable ID and exposes it as a dialog.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
}

impl ParentElement for ModalSurface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for ModalSurface {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for ModalSurface {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!("rendering modal surface");
        let mut base = self.base.elevation_3(cx);
        if crate::forced_colors_active(cx) {
            base.style().box_shadow = Some(Vec::new());
            base = base
                .border_1()
                .border_color(crate::palette(cx).text)
                .text_color(crate::palette(cx).text);
        }
        match self.id {
            Some(id) => base.id(id).role(Role::Dialog).into_any_element(),
            None => base.into_any_element(),
        }
    }
}
