//! A horizontal radio group drawn with the same Zed ButtonLike as Button.

use crate::{
    ButtonSize, ButtonStyle, Icon, IconName, Label, TextColor, Tooltip,
    button::{FieldAccessibility, TooltipBuilder, stateful_div_mut, style_forced_button},
    h_flex,
    radio_group::{radio_focus, write_radio_option},
    toolbar::{Activate, RovingGroup, RovingKind},
};
use gpui::{
    AnyElement, AnyView, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node, Orientation, Role},
    div,
    prelude::FluentBuilder,
    px,
};
use std::{collections::HashSet, rc::Rc};
use theme::ActiveTheme;
use ui::{ButtonCommon, Disableable};

type Choose = Box<dyn Fn(usize, bool, &mut Window, &mut App)>;
type MountOption = Box<dyn Fn(usize, Node, Stateful<Div>, Option<Activate>) -> Stateful<Div>>;

#[derive(Default)]
struct MissingLabels(HashSet<ElementId>);
impl gpui::Global for MissingLabels {}

struct Choice {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    disabled: bool,
}

/// A controlled choice between joined buttons. The caller owns the selected index.
#[derive(IntoElement)]
pub struct ToggleButtonGroup {
    id: ElementId,
    label: SharedString,
    options: Vec<Choice>,
    selected: Option<usize>,
    disabled: bool,
    arrows: bool,
    focus: Option<FocusHandle>,
    field: FieldAccessibility,
    tooltip: Option<TooltipBuilder>,
    choose: Option<Choose>,
    segment: Option<MountOption>,
}

impl ToggleButtonGroup {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            options: Vec::new(),
            selected: Some(0),
            disabled: false,
            arrows: true,
            focus: None,
            field: FieldAccessibility::default(),
            tooltip: None,
            choose: None,
            segment: None,
        }
    }

    fn push(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: Option<IconName>,
        disabled: bool,
    ) -> Self {
        self.options.push(Choice {
            id: id.into(),
            label: label.into(),
            icon,
            disabled,
        });
        self
    }

    pub fn option(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.push(id, label, None, false)
    }

    /// The label names the icon for assistive technology and is also its tooltip.
    pub fn icon_option(
        self,
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
    ) -> Self {
        self.push(id, label, Some(icon), false)
    }

    pub fn option_disabled(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.push(id, label, None, true)
    }

    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    pub fn on_change(mut self, callback: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.choose = Some(Box::new(move |index, _, window, cx| {
            callback(index, window, cx)
        }));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Set to false when the parent owns keyboard navigation and activation.
    pub fn arrows(mut self, arrows: bool) -> Self {
        self.arrows = arrows;
        self
    }

    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    fn group_node(&self) -> Node {
        let mut node = Node::new(Role::RadioGroup);
        self.write_group(&mut node);
        node
    }

    fn write_group(&self, node: &mut Node) {
        node.set_label(self.label.to_string());
        node.set_orientation(Orientation::Horizontal);
        node.set_size_of_set(self.options.len());
        self.field.write(node);
        if self.disabled {
            node.set_disabled();
        }
    }

    fn write_option(&self, index: usize, node: &mut Node) {
        let choice = &self.options[index];
        write_radio_option(
            node,
            &choice.label,
            index,
            self.options.len(),
            self.selected == Some(index),
            self.disabled || choice.disabled,
            self.choose.is_some(),
        );
        if !self.arrows {
            node.remove_action(Action::Focus);
        }
    }

    fn option_node(&self, index: usize) -> Node {
        let mut node = Node::new(Role::RadioButton);
        self.write_option(index, &mut node);
        node
    }

    #[doc(hidden)]
    pub fn a11y_nodes(&self) -> (Node, Vec<Node>) {
        (
            self.group_node(),
            (0..self.options.len())
                .map(|index| self.option_node(index))
                .collect(),
        )
    }

    fn activate(&self, index: usize, accessibility: bool, window: &mut Window, cx: &mut App) {
        let Some(choose) = &self.choose else { return };
        // A segment click can commit an already displayed keyboard draft.
        // The picker logs the commit or refusal without its caller's private id.
        if self.segment.is_some() {
            choose(index, accessibility, window, cx);
            return;
        }
        if self.selected == Some(index) {
            return;
        }
        let _span = tracing::debug_span!(
            "form-control-change", control = "toggle_button_group", id = %self.id
        )
        .entered();
        tracing::debug!("reporting form control change");
        choose(index, accessibility, window, cx);
    }

    // An empty time field has no period yet. The picker mounts its semantic
    // nodes on the same elements, with the group's actual accessibility action.
    pub(crate) fn into_segment(
        mut self,
        selected: Option<usize>,
        choose: impl Fn(usize, bool, &mut Window, &mut App) + 'static,
        mount: impl Fn(usize, Node, Stateful<Div>, Option<Activate>) -> Stateful<Div> + 'static,
        cx: &App,
    ) -> (Node, Stateful<Div>) {
        self.selected = selected;
        self.choose = Some(Box::new(choose));
        self.segment = Some(Box::new(mount));
        (self.group_node(), self.row(cx))
    }

    fn entry(&self) -> Option<usize> {
        self.selected
            .filter(|&index| {
                self.options
                    .get(index)
                    .is_some_and(|choice| !choice.disabled)
            })
            .or_else(|| self.options.iter().position(|choice| !choice.disabled))
    }

    fn row(mut self, cx: &App) -> Stateful<Div> {
        let tooltip = self.tooltip.take();
        let entry = self.entry();
        let group = Rc::new(self);
        let mut row = h_flex()
            .id(group.id.clone())
            .debug_selector(|| group.id.to_string())
            .role(Role::RadioGroup)
            .flex_none()
            .self_start()
            .when(group.segment.is_none(), |row| {
                let group = group.clone();
                row.a11y_synthetic_children(move |builder| group.write_group(builder.parent_node()))
            })
            .when_some(tooltip, |row, tooltip| row.tooltip(tooltip));
        if !group.arrows
            && !group.disabled
            && let Some(focus) = &group.focus
        {
            row = row.track_focus(focus);
        }
        for index in 0..group.options.len() {
            if index > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .w(px(1.)) // ui-rules: 1 px separator between joined buttons
                        .h(ButtonSize::Default.rems())
                        .bg(cx.theme().colors().border_variant),
                );
            }
            row = row.child(ToggleOption {
                group: group.clone(),
                index,
                entry: entry == Some(index),
            });
        }
        row
    }
}

impl RenderOnce for ToggleButtonGroup {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let arrows = self.arrows;
        if !arrows {
            self.focus = self
                .focus
                .filter(|_| !self.disabled)
                .map(|focus| focus.tab_stop(false));
        }
        let focus = self.focus.clone();
        let row = self.row(cx);
        if arrows {
            RovingGroup::new(row, RovingKind::Radio, true).into_any_element()
        } else if let Some(focus) = focus {
            crate::button::with_focus_ring(row, &focus, window, cx)
                .self_start()
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

#[derive(IntoElement)]
struct ToggleOption {
    group: Rc<ToggleButtonGroup>,
    index: usize,
    entry: bool,
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn debug_render_toggle_option_with_root(
    group: ToggleButtonGroup,
    index: usize,
    root: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    ToggleOption {
        entry: group.entry() == Some(index),
        group: Rc::new(group),
        index,
    }
    .decorate(root.into_element(), window, cx)
}

impl RenderOnce for ToggleOption {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let choice = &self.group.options[self.index];
        if choice.label.is_empty()
            && cx
                .default_global::<MissingLabels>()
                .0
                .insert(choice.id.clone())
        {
            tracing::warn!("toggle button option has no label");
        }
        let enabled = !self.group.disabled && !choice.disabled;
        let selected = self.group.selected == Some(self.index);
        let color = if !enabled {
            TextColor::Disabled
        } else if selected {
            TextColor::Accent
        } else {
            TextColor::Default
        };
        let button = ui::ButtonLike::new(choice.id.clone())
            .aria_role(Role::RadioButton)
            .disabled(!enabled)
            .style(if selected {
                ui::ButtonStyle::Tinted(ui::TintColor::Accent)
            } else {
                ui::ButtonStyle::Subtle
            });
        let button = match choice.icon {
            Some(icon) => button
                .child(Icon::new(icon).color(color))
                .when(!choice.label.is_empty(), |button| {
                    button.tooltip(Tooltip::text(choice.label.clone()))
                }),
            None => button.child(Label::new(choice.label.clone()).color(color)),
        };
        let element = button.render(window, cx).into_element();
        self.decorate(element, window, cx)
    }
}

impl ToggleOption {
    fn decorate(
        self,
        mut element: impl gpui::Element,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // The pinned ButtonLike exposes no public square-middle rounding or
        // radio metadata. Decorate its root, keeping just one interactive node.
        let Some(root) = stateful_div_mut(&mut element, "toggle_button_group", cx) else {
            return element.into_any_element();
        };
        let Self {
            group,
            index,
            entry,
        } = self;
        let choice = &group.options[index];
        let enabled = !group.disabled && !choice.disabled;
        let selected = group.selected == Some(index);
        let activate: Activate = {
            let group = group.clone();
            Rc::new(move |window, cx| group.activate(index, false, window, cx))
        };
        let focus = group.arrows.then(|| {
            radio_focus(
                &choice.id,
                group.focus.as_ref(),
                enabled,
                entry,
                activate.clone(),
                window,
                cx,
            )
        });
        if let Some(palette) = crate::forced_colors::active_palette(cx) {
            style_forced_button(ButtonStyle::Subtle, !enabled, selected, palette, cx)(root);
        }
        let mut button = std::mem::replace(root, div().id("toggle-button-root"))
            .debug_selector(|| choice.id.to_string())
            .rounded_none()
            .when(index == 0, |button| button.rounded_l_sm())
            .when(index + 1 == group.options.len(), |button| {
                button.rounded_r_sm()
            })
            .when_some(focus.as_ref(), |button, focus| button.track_focus(focus))
            .when(!enabled, |button| {
                button.capture_any_mouse_down(|_, window, _| window.prevent_default())
            });
        let click = if enabled && group.choose.is_some() {
            button = button.on_click(move |_, window, cx| {
                cx.stop_propagation();
                activate(window, cx);
            });
            let group = group.clone();
            Some(Rc::new(move |window: &mut Window, cx: &mut App| {
                group.activate(index, true, window, cx)
            }) as Activate)
        } else {
            None
        };
        let button = if let Some(mount) = &group.segment {
            mount(index, group.option_node(index), button, click)
        } else {
            button
                .a11y_synthetic_children(move |builder| {
                    group.write_option(index, builder.parent_node())
                })
                .when_some(click, |button, click| {
                    button.on_a11y_action(Action::Click, move |_, window, cx| click(window, cx))
                })
        };
        button
            .when(
                enabled
                    && focus.is_some_and(|focus| focus.is_focused(window))
                    && window.last_input_was_keyboard(),
                |button| button.relative().child(crate::button::focus_ring(cx)),
            )
            .into_any_element()
    }
}
