//! Adapts Zed's switch at revision ddb90e5, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{
    button::TooltipBuilder,
    colors::{ToggleRole, ToggleState, indicator_surface, toggle_colors},
};
use gpui::{
    AnyView, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node, Toggled},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;
use ui::DynamicSpacing;

type OnToggle = Box<dyn Fn(bool, &mut Window, &mut App)>;

/// A named on/off switch. The caller supplies its current state.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    label: SharedString,
    description: Option<SharedString>,
    show_label: bool,
    on: bool,
    disabled: bool,
    invalid: bool,
    focus: Option<gpui::FocusHandle>,
    on_toggle: Option<OnToggle>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self {
            id: id.into(),
            tooltip: None,
            label: label.into(),
            description: None,
            show_label: false,
            on,
            disabled: false,
            invalid: false,
            focus: None,
            on_toggle: None,
        }
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.description = description;
        self.invalid = invalid;
        self
    }
    pub fn with_focus_handle(mut self, focus: gpui::FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }

    pub fn on_toggle(mut self, callback: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(callback));
        self
    }
    fn write_a11y(&self, node: &mut Node) {
        node.set_label(self.label.to_string());
        if let Some(description) = &self.description {
            node.set_description(description.to_string());
        }
        if self.invalid {
            node.set_invalid(gpui::accesskit::Invalid::True);
        }
        node.set_toggled(if self.on {
            Toggled::True
        } else {
            Toggled::False
        });
        if self.disabled {
            node.set_disabled();
            node.remove_action(Action::Focus);
        } else {
            node.add_action(Action::Focus);
        }
        if self.disabled || self.on_toggle.is_none() {
            node.remove_action(Action::Click);
        } else {
            node.add_action(Action::Click);
        }
    }

    #[doc(hidden)]
    pub fn a11y_node(&self) -> Node {
        let mut node = Node::new(Role::Switch);
        self.write_a11y(&mut node);
        node
    }

    fn change(&self, window: &mut Window, cx: &mut App) {
        if let Some(callback) = &self.on_toggle {
            let _span =
                tracing::debug_span!("form-control-change", control = "switch", id = %self.id)
                    .entered();
            tracing::debug!("reporting form control change");
            callback(!self.on, window, cx);
        }
    }
}

impl RenderOnce for Switch {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tooltip = self.tooltip.take();
        tracing::trace!(id = %self.id, "rendering switch");
        let enabled = self.on_toggle.is_some() && !self.disabled;
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.focus
                .clone()
                .unwrap_or_else(|| crate::button::control_focus(&self.id, window, cx)),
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
        let look = toggle_colors(
            ToggleState {
                role: ToggleRole::Switch,
                on: self.on,
                disabled: self.disabled,
            },
            cx,
        );
        let group = format!("switch_group_{:?}", self.id);
        let on = self.on;

        let control = Rc::new(self);
        let switch = crate::h_flex()
            .id(control.id.clone())
            .role(Role::Switch)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .on_a11y_action(Action::Click, {
                let control = control.clone();
                move |_, window, cx| {
                    if control.disabled {
                        tracing::trace!(
                            control = "switch",
                            action = "click",
                            reason = "disabled",
                            "form control action refused"
                        );
                        return;
                    }
                    let _span = tracing::info_span!(
                        "form-control-a11y",
                        control = "switch",
                        action = "click"
                    )
                    .entered();
                    control.change(window, cx);
                }
            })
            .when(control.disabled, |switch| {
                switch
                    .capture_any_mouse_down(|_, window, _| {
                        window.prevent_default();
                        tracing::trace!(
                            control = "switch",
                            action = "pointer",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
                    .on_a11y_action(Action::Focus, |_, _, _| {
                        tracing::trace!(
                            control = "switch",
                            action = "focus",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
            })
            .track_focus(&focus)
            .group(group.clone())
            .relative()
            .when_some(look.forced, |e, forced| {
                e.when(enabled, |e| {
                    e.hover(move |s| s.border_1().border_color(forced.row_border))
                        .active(move |s| s.border_b_2().border_color(forced.row_border))
                })
                .when_some(forced.row_text, |s, color| s.text_color(color))
            })
            .when(control.show_label, |switch| switch.gap_2())
            .when(enabled, |switch| {
                let control = control.clone();
                switch.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    control.change(window, cx);
                })
            })
            .child(
                crate::h_flex()
                    .w(DynamicSpacing::Base32.rems(cx))
                    .h(DynamicSpacing::Base20.rems(cx))
                    .when(on, |track| track.justify_end())
                    .rounded_full()
                    .px(DynamicSpacing::Base02.px(cx))
                    .relative()
                    .map(|track| match look.forced {
                        Some(_) => track.text_color(look.mark).child(indicator_surface(
                            look.fill,
                            look.border,
                            gpui::px(1.), // ui-rules: 1 px control outline
                            |bounds, _, _| bounds.size.height / 2.,
                        )),
                        // ui-rules: 1 px control outline
                        None => track.bg(look.fill).border_1().border_color(look.border),
                    })
                    .when_some(look.hover_fill.filter(|_| enabled), |track, hover| {
                        track.group_hover(group, move |style| style.bg(hover))
                    })
                    .child(
                        div()
                            .size(DynamicSpacing::Base12.rems(cx))
                            .rounded_full()
                            .bg(look.mark)
                            .opacity(look.mark_opacity),
                    ),
            )
            .when(control.show_label, |switch| {
                switch.child(
                    div().debug_selector(|| "switch-label".into()).child(
                        crate::Label::new(control.label.clone())
                            .when(control.disabled, |label| label.color(look.label)),
                    ),
                )
            })
            .when(
                enabled && focus.is_focused(window) && window.last_input_was_keyboard(),
                |switch| {
                    let ring = crate::checkbox::control_row_focus_ring(cx);
                    switch.child(ring.when(!control.show_label, |ring| ring.rounded_full()))
                },
            );
        let metadata = control.clone();
        let switch = crate::a11y_producer::produce(switch.into_element(), move |_, node, _, _| {
            metadata.write_a11y(node);
            Vec::new()
        });
        toolbar.wrap(
            div()
                .debug_selector(|| control.id.to_string())
                .child(switch)
                .when_some(row_control, |element, wrap| wrap(element)),
        )
    }
}
