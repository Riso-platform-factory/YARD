//! A controlled checkbox with an optional mixed state.

use crate::button::{FieldAccessibility, TooltipBuilder};
use crate::{
    Icon, IconName, IconSize, Label, Space,
    button::control_focus,
    colors::{ToggleRole, ToggleState, indicator_surface, toggle_colors},
    h_flex,
    toolbar::toolbar_control,
};
use gpui::{
    AnyView, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node, Role, Toggled},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;

pub(crate) fn control_row_focus_ring(cx: &App) -> Div {
    let outset = -Space::S2.rems(cx);
    crate::button::focus_ring(cx)
        .top(outset)
        .bottom(outset)
        .left(outset)
        .right(outset)
}

/// The value supplied by the checkbox's owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckState {
    Unchecked,
    Checked,
    Indeterminate,
}

type OnChange = Rc<dyn Fn(CheckState, &mut Window, &mut App)>;

/// A checkbox that reports the next value to its owner.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    field: FieldAccessibility,
    focus: Option<FocusHandle>,
    label: SharedString,
    state: CheckState,
    disabled: bool,
    on_change: Option<OnChange>,
}

impl Checkbox {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        state: CheckState,
    ) -> Self {
        Self {
            id: id.into(),
            tooltip: None,
            field: FieldAccessibility::default(),
            focus: None,
            label: label.into(),
            state,
            disabled: false,
            on_change: None,
        }
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.field.description = Some(description.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(
        mut self,
        callback: impl Fn(CheckState, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    fn write_a11y(&self, node: &mut Node) {
        node.set_label(self.label.to_string());
        self.field.write(node);
        // TODO(form-controls): The pinned macOS adapter reports Mixed as checked.
        // Upgrade AccessKit with GPUI (stability roadmap S14).
        // https://github.com/Riso-platform-factory/YARD/issues/60
        node.set_toggled(match self.state {
            CheckState::Unchecked => Toggled::False,
            CheckState::Checked => Toggled::True,
            CheckState::Indeterminate => Toggled::Mixed,
        });
        if self.disabled {
            node.set_disabled();
            node.remove_action(Action::Click);
            node.remove_action(Action::Focus);
        } else {
            node.add_action(Action::Focus);
            if self.on_change.is_some() {
                node.add_action(Action::Click);
            } else {
                node.remove_action(Action::Click);
            }
        }
    }

    #[doc(hidden)]
    pub fn a11y_node(&self) -> Node {
        let mut node = Node::new(Role::CheckBox);
        self.write_a11y(&mut node);
        node
    }

    #[doc(hidden)]
    pub fn a11y_click(&self, window: &mut Window, cx: &mut App) {
        if self.disabled {
            tracing::trace!(
                control = "checkbox",
                action = "click",
                reason = "disabled",
                "form control action refused"
            );
            return;
        }
        let _span =
            tracing::info_span!("form-control-a11y", control = "checkbox", action = "click")
                .entered();
        self.change(window, cx);
    }

    fn change(&self, window: &mut Window, cx: &mut App) {
        if let Some(callback) = &self.on_change {
            let _span =
                tracing::debug_span!("form-control-change", control = "checkbox", id = %self.id)
                    .entered();
            tracing::debug!("reporting form control change");
            let next = if self.state == CheckState::Checked {
                CheckState::Unchecked
            } else {
                CheckState::Checked
            };
            callback(next, window, cx);
        }
    }
}

impl RenderOnce for Checkbox {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tooltip = self.tooltip.take();
        let enabled = !self.disabled;
        let (focus, toolbar) = toolbar_control(
            self.focus
                .take()
                .unwrap_or_else(|| control_focus(&self.id, window, cx)),
            enabled,
            window,
            cx,
        );
        let row_control = crate::virtual_list::controls::register(
            &self.id,
            &focus,
            enabled,
            true,
            window,
            || (self.a11y_node(), None),
        );
        let state = self.state;
        let icon = match state {
            CheckState::Unchecked => None,
            CheckState::Checked => Some(IconName::Check),
            CheckState::Indeterminate => Some(IconName::Dash),
        };
        let look = toggle_colors(
            ToggleState {
                role: ToggleRole::Checkbox,
                on: state != CheckState::Unchecked,
                disabled: self.disabled,
            },
            cx,
        );
        let indicator = h_flex()
            .debug_selector(|| "checkbox-indicator".into())
            .size(Space::S16.rems(cx))
            .flex_none()
            .justify_center()
            .rounded_sm()
            .map(|indicator| match look.forced {
                Some(_) => {
                    indicator
                        .text_color(look.mark)
                        .relative()
                        .child(indicator_surface(
                            look.fill,
                            look.border,
                            gpui::px(1.), // ui-rules: 1 px control outline
                            |_, window, cx| Space::S2.rems(cx).to_pixels(window.rem_size()),
                        ))
                }
                // ui-rules: 1 px checkbox outline
                None => indicator.border_1().border_color(look.border),
            })
            .bg(look.fill)
            .children(icon.map(|icon| Icon::new(icon).size(IconSize::Small).tint(look.mark)));
        let label = self.label.clone();
        let checkbox = Rc::new(self);
        let element = h_flex()
            .id(checkbox.id.clone())
            .debug_selector(|| checkbox.id.to_string())
            .role(Role::CheckBox)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .track_focus(&focus)
            .a11y_synthetic_children({
                let checkbox = checkbox.clone();
                move |builder| checkbox.write_a11y(builder.parent_node())
            })
            .on_a11y_action(Action::Click, {
                let checkbox = checkbox.clone();
                move |_, window, cx| checkbox.a11y_click(window, cx)
            })
            .gap(Space::S6.rems(cx))
            .relative()
            .when_some(look.forced.filter(|_| enabled), |e, forced| {
                e.hover(move |s| s.border_1().border_color(forced.row_border))
                    .active(move |s| s.border_b_2().border_color(forced.row_border))
            })
            .when(!enabled, |element| {
                element
                    .opacity(look.row_opacity)
                    .capture_any_mouse_down(|_, window, _| {
                        window.prevent_default();
                        tracing::trace!(
                            control = "checkbox",
                            action = "pointer",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
                    .on_a11y_action(Action::Focus, |_, _, _| {
                        tracing::trace!(
                            control = "checkbox",
                            action = "focus",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
            })
            .child(indicator)
            .child(
                div()
                    .debug_selector(|| "checkbox-label".into())
                    .child(Label::new(label).when(!enabled, |label| label.color(look.label))),
            )
            .when(
                enabled && focus.is_focused(window) && window.last_input_was_keyboard(),
                |element| element.child(control_row_focus_ring(cx)),
            )
            .when(enabled && checkbox.on_change.is_some(), |element| {
                element.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    checkbox.change(window, cx);
                })
            });
        toolbar.wrap(
            div()
                .child(element)
                .when_some(row_control, |element, wrap| wrap(element)),
        )
    }
}
