//! A controlled checkbox with an optional mixed state.

use crate::button::{FieldAccessibility, TooltipBuilder};
use crate::control_shell::{ControlShell, FormInteraction, control_row_focus_ring};
use crate::{
    Icon, IconName, IconSize, Label, Space,
    colors::{ToggleRole, ToggleState, indicator_box, toggle_colors},
    h_flex,
};
use gpui::{
    AnyView, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node, Role, Toggled},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;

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
        FormInteraction::run_a11y_click(
            "checkbox",
            self.disabled,
            |window, cx| self.change(window, cx),
            window,
            cx,
        );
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
        let shell = ControlShell::new(&self.id, self.focus.take(), enabled, window, cx, || {
            (self.a11y_node(), None)
        });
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
        let indicator = indicator_box(&look, |_, window, cx| {
            Space::S2.rems(cx).to_pixels(window.rem_size())
        })
        .debug_selector(|| "checkbox-indicator".into())
        .size(Space::S16.rems(cx))
        .flex_none()
        .justify_center()
        .rounded_sm()
        .children(icon.map(|icon| Icon::new(icon).size(IconSize::Small).tint(look.mark)));
        let label = self.label.clone();
        let show_ring = shell.show_focus_ring(window);
        let checkbox = Rc::new(self);
        let activate = checkbox.on_change.is_some().then(|| {
            let checkbox = checkbox.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| checkbox.change(window, cx)) as _
        });
        let element = h_flex()
            .id(checkbox.id.clone())
            .debug_selector(|| checkbox.id.to_string())
            .role(Role::CheckBox)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .track_focus(shell.focus())
            .a11y_synthetic_children({
                let checkbox = checkbox.clone();
                move |builder| checkbox.write_a11y(builder.parent_node())
            })
            .gap(Space::S6.rems(cx))
            .relative()
            .when_some(look.forced.filter(|_| enabled), |e, forced| {
                e.hover(move |s| s.border_1().border_color(forced.row_border))
                    .active(move |s| s.border_b_2().border_color(forced.row_border))
            })
            .when(!enabled, |element| element.opacity(look.row_opacity))
            .child(indicator)
            .child(
                div()
                    .debug_selector(|| "checkbox-label".into())
                    .child(Label::new(label).when(!enabled, |label| label.color(look.label))),
            )
            .when(show_ring, |element| {
                element.child(control_row_focus_ring(cx))
            });
        let element = FormInteraction::new("checkbox", checkbox.disabled, activate).attach(element);
        shell.wrap_child(element)
    }
}
