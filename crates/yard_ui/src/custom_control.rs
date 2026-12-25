//! Button behavior for content drawn by the application.

use crate::toolbar::{Activate, toolbar_control};
use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Role, SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Window,
    accesskit::{Action, Node},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;

/// An application-styled button that joins toolbar and virtual list navigation.
///
/// Reuse the same focus handle across renders. The label is its accessible
/// name. Supply the visible content with `child` or `children`.
#[derive(IntoElement)]
pub struct CustomControl {
    base: Div,
    id: ElementId,
    focus: FocusHandle,
    label: SharedString,
    disabled: bool,
    on_click: Option<Activate>,
}

impl CustomControl {
    pub fn new(
        id: impl Into<ElementId>,
        focus: FocusHandle,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            base: div(),
            id: id.into(),
            focus,
            label: label.into(),
            disabled: false,
            on_click: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(callback));
        self
    }

    fn activation(&self) -> impl Fn(&mut Window, &mut App) + Clone + use<> {
        let id = self.id.clone();
        let disabled = self.disabled;
        let callback = self.on_click.clone();
        move |window, cx| {
            if disabled {
                tracing::trace!(id = %id, reason = "disabled", "custom control click refused");
            } else if let Some(callback) = &callback {
                let _span = tracing::debug_span!("custom-control-click", id = %id).entered();
                callback(window, cx);
            }
        }
    }

    #[doc(hidden)]
    pub fn a11y_click(&self, window: &mut Window, cx: &mut App) {
        self.activation()(window, cx);
    }
}

impl ParentElement for CustomControl {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for CustomControl {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for CustomControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let click = self.activation();
        let enabled = !self.disabled;
        let (focus, toolbar) = toolbar_control(self.focus, enabled, window, cx);
        let write_a11y = move |node: &mut Node| {
            node.set_label(self.label.to_string());
            if enabled {
                node.add_action(Action::Focus);
                node.add_action(Action::Click);
            } else {
                node.set_disabled();
                node.remove_action(Action::Focus);
                node.remove_action(Action::Click);
            }
        };
        let row_control = crate::virtual_list::controls::register(
            &self.id,
            &focus,
            enabled,
            true,
            window,
            || {
                let mut node = Node::new(Role::Button);
                write_a11y(&mut node);
                (node, None)
            },
        );
        let control = self
            .base
            .id(self.id)
            .role(Role::Button)
            .track_focus(&focus)
            .on_a11y_action(Action::Click, {
                let click = click.clone();
                move |_, window, cx| click(window, cx)
            })
            .when(!enabled, |control| {
                control
                    .capture_any_mouse_down(|_, window, _| {
                        window.prevent_default();
                        tracing::trace!(reason = "disabled", "custom control pointer refused");
                    })
                    .on_a11y_action(Action::Focus, |_, _, _| {
                        tracing::trace!(reason = "disabled", "custom control focus refused");
                    })
            })
            .when(enabled, |control| {
                // GPUI sends pointer clicks, Enter and Space to this listener.
                control.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click(window, cx);
                })
            })
            .when(
                enabled && focus.is_focused(window) && window.last_input_was_keyboard(),
                |control| control.child(crate::button::focus_ring(cx)),
            );
        let control = crate::a11y_producer::produce(control, move |_, node, _, _| {
            write_a11y(node);
            Vec::new()
        });
        toolbar.wrap(
            div()
                .child(control)
                .when_some(row_control, |div, wrap| wrap(div)),
        )
    }
}
