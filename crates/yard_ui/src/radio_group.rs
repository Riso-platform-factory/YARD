//! A controlled group of mutually exclusive choices.

use crate::button::{FieldAccessibility, TooltipBuilder};
use crate::{
    Label, Space, TextColor,
    button::control_focus,
    h_flex,
    toolbar::{Activate, RovingGroup, RovingKind, roving_member},
    v_flex,
};
use gpui::{
    AnyView, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node, Orientation, Role, Toggled},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;
use theme::ActiveTheme;

type OnChange = Box<dyn Fn(usize, &mut Window, &mut App)>;

/// A radio group with one tab stop. The caller supplies the selected index.
#[derive(IntoElement)]
pub struct RadioGroup {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    field: FieldAccessibility,
    focus: Option<FocusHandle>,
    label: SharedString,
    show_label: bool,
    options: Vec<OptionSpec>,
    selected: Option<usize>,
    horizontal: bool,
    disabled: bool,
    on_change: Option<OnChange>,
}

struct OptionSpec {
    id: ElementId,
    label: SharedString,
    disabled: bool,
}

impl RadioGroup {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            tooltip: None,
            field: FieldAccessibility::default(),
            focus: None,
            label: label.into(),
            show_label: true,
            options: Vec::new(),
            selected: None,
            horizontal: false,
            disabled: false,
            on_change: None,
        }
    }

    fn push_option(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        disabled: bool,
    ) -> Self {
        self.options.push(OptionSpec {
            id: id.into(),
            label: label.into(),
            disabled,
        });
        self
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

    pub fn option(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.push_option(id, label, false)
    }

    pub fn option_disabled(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.push_option(id, label, true)
    }

    pub fn selected(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    /// Shows the legend above the options. The group's accessible name is always its label.
    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, callback: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(callback));
        self
    }

    fn write_group_a11y(&self, node: &mut Node) {
        node.set_label(self.label.to_string());
        self.field.write(node);
        node.set_orientation(if self.horizontal {
            Orientation::Horizontal
        } else {
            Orientation::Vertical
        });
        node.set_size_of_set(self.options.len());
        if self.disabled {
            node.set_disabled();
        }
    }

    fn write_option_a11y(&self, index: usize, node: &mut Node) {
        let option = &self.options[index];
        write_radio_option(
            node,
            &option.label,
            index,
            self.options.len(),
            self.selected == Some(index),
            self.disabled || option.disabled,
            self.on_change.is_some(),
        );
    }

    #[doc(hidden)]
    pub fn a11y_nodes(&self) -> (Node, Vec<Node>) {
        let mut group = Node::new(Role::RadioGroup);
        self.write_group_a11y(&mut group);
        let options = (0..self.options.len())
            .map(|index| {
                let mut node = Node::new(Role::RadioButton);
                self.write_option_a11y(index, &mut node);
                node
            })
            .collect();
        (group, options)
    }

    fn change(&self, index: usize, window: &mut Window, cx: &mut App) {
        if self.selected != Some(index)
            && let Some(callback) = &self.on_change
        {
            let _span =
                tracing::debug_span!("form-control-change", control = "radio_group", id = %self.id)
                    .entered();
            tracing::debug!("reporting form control change");
            callback(index, window, cx);
        }
    }
}

pub(crate) fn write_radio_option(
    node: &mut Node,
    label: &str,
    index: usize,
    size: usize,
    selected: bool,
    disabled: bool,
    clickable: bool,
) {
    node.set_label(label.to_string());
    node.set_selected(selected);
    node.set_toggled(if selected {
        Toggled::True
    } else {
        Toggled::False
    });
    node.set_position_in_set(index);
    node.set_size_of_set(size);
    if disabled {
        node.set_disabled();
        node.remove_action(Action::Focus);
        node.remove_action(Action::Click);
    } else {
        node.add_action(Action::Focus);
        if clickable {
            node.add_action(Action::Click);
        } else {
            node.remove_action(Action::Click);
        }
    }
}

pub(crate) fn radio_focus(
    id: &ElementId,
    owner: Option<&FocusHandle>,
    enabled: bool,
    entry: bool,
    activate: Activate,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let mut focus = control_focus(id, window, cx);
    if entry && let Some(handle) = owner {
        // The owner may accept an arrow or click and make the focused option
        // the new entry. Keep focus on it as the caller's handle moves here.
        if enabled && focus.is_focused(window) {
            handle.focus(window, cx);
        }
        focus = handle.clone();
    }
    roving_member(RovingKind::Radio, focus, enabled, entry, Some(activate))
}

impl RenderOnce for RadioGroup {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tooltip = self.tooltip.take();
        let entry = self
            .selected
            .filter(|index| {
                self.options
                    .get(*index)
                    .is_some_and(|option| !option.disabled)
            })
            .or_else(|| self.options.iter().position(|option| !option.disabled));
        let group = Rc::new(self);
        let row_group_node = crate::virtual_list::controls::in_row().then(|| {
            let mut node = Node::new(Role::RadioGroup);
            group.write_group_a11y(&mut node);
            Rc::new(node)
        });
        let options = v_flex()
            .items_start()
            .when(group.horizontal, |options| options.flex_row())
            .gap(Space::S8.rems(cx))
            .children((0..group.options.len()).map(|index| RadioOption {
                group: group.clone(),
                index,
                entry: entry == Some(index),
                row_group_node: row_group_node.clone(),
            }));
        let element = v_flex()
            .id(group.id.clone())
            .debug_selector(|| group.id.to_string())
            .role(Role::RadioGroup)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .a11y_synthetic_children({
                let group = group.clone();
                move |builder| group.write_group_a11y(builder.parent_node())
            })
            .items_start()
            .gap(Space::S8.rems(cx))
            .when(group.show_label, |element| {
                element.child(
                    div()
                        .debug_selector(|| "radio-group-label".into())
                        .child(Label::new(group.label.clone())),
                )
            })
            .child(options);
        RovingGroup::new(element, RovingKind::Radio, true)
    }
}

#[derive(IntoElement)]
struct RadioOption {
    group: Rc<RadioGroup>,
    index: usize,
    entry: bool,
    row_group_node: Option<Rc<Node>>,
}

impl RenderOnce for RadioOption {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            group,
            index,
            entry,
            row_group_node,
        } = self;
        let option = &group.options[index];
        let enabled = !group.disabled && !option.disabled;
        let activate: Activate = {
            let group = group.clone();
            Rc::new(move |window, cx| group.change(index, window, cx))
        };
        let focus = radio_focus(
            &option.id,
            group.focus.as_ref(),
            enabled,
            entry,
            activate.clone(),
            window,
            cx,
        );
        let row_control = crate::virtual_list::controls::register(
            &option.id,
            &focus,
            enabled,
            self.entry || focus.is_focused(window),
            window,
            || {
                let mut node = Node::new(Role::RadioButton);
                group.write_option_a11y(index, &mut node);
                (
                    node,
                    Some((
                        group.id.clone(),
                        row_group_node.clone().expect("radio group in row scope"),
                    )),
                )
            },
        );
        let theme = cx.theme();
        let colors = theme.colors();
        let forced = crate::forced_colors_active(cx);
        let button_text = crate::colors::overlay_palette(cx)
            .map(|p| gpui::Hsla::from(p[3]))
            .unwrap_or(colors.text);
        let selected = group.selected == Some(index);
        let element = h_flex()
            .id(option.id.clone())
            .debug_selector(|| option.id.to_string())
            .role(Role::RadioButton)
            .track_focus(&focus)
            .a11y_synthetic_children({
                let group = group.clone();
                move |builder| group.write_option_a11y(index, builder.parent_node())
            })
            .on_a11y_action(Action::Click, {
                let activate = activate.clone();
                move |_, window, cx| {
                    if !enabled {
                        tracing::trace!(
                            control = "radio_group",
                            action = "click",
                            reason = "disabled",
                            "form control action refused"
                        );
                        return;
                    }
                    let _span = tracing::info_span!(
                        "form-control-a11y",
                        control = "radio_group",
                        action = "click"
                    )
                    .entered();
                    activate(window, cx);
                }
            })
            .gap(Space::S6.rems(cx))
            .relative()
            .when(forced && enabled, |e| {
                e.group("forced-radio")
                    .hover(|s| s.border_1().border_color(colors.text))
                    .active(|s| s.border_b_2().border_color(colors.text))
            })
            .when(enabled, |element| {
                element.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    activate(window, cx);
                })
            })
            .when(!enabled, |element| {
                element
                    .opacity(if forced { 1.0 } else { 0.5 })
                    .capture_any_mouse_down(|_, window, _| {
                        window.prevent_default();
                        tracing::trace!(
                            control = "radio_group",
                            action = "pointer",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
                    .on_a11y_action(Action::Focus, |_, _, _| {
                        tracing::trace!(
                            control = "radio_group",
                            action = "focus",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
            })
            .child(
                h_flex()
                    .size(Space::S16.rems(cx))
                    .flex_none()
                    .justify_center()
                    .rounded_full()
                    .when(!forced, |i| i.border_1())
                    .relative()
                    .when(forced, |i| {
                        i.child(forced_indicator_surface(
                            if selected && enabled {
                                colors.element_selected
                            } else {
                                colors.element_background
                            },
                            if enabled {
                                button_text
                            } else {
                                colors.text_disabled
                            },
                            gpui::px(1.), // ui-rules: 1 px radio outline
                        ))
                    }) // ui-rules: 1 px radio outline
                    .border_color(if forced {
                        if enabled {
                            button_text
                        } else {
                            colors.text_disabled
                        }
                    } else {
                        colors.border
                    })
                    .bg(if forced && selected && enabled {
                        colors.element_selected
                    } else {
                        colors.element_background
                    })
                    .when(forced && enabled, |indicator| {
                        indicator.child(
                            div()
                                .id("forced-radio-state")
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .group_hover("forced-radio", |s| {
                                    s.border_1().border_color(if selected {
                                        gpui::Hsla::from(
                                            crate::colors::overlay_palette(cx).unwrap()[5],
                                        )
                                    } else {
                                        button_text
                                    })
                                })
                                .group_active("forced-radio", |s| s.border_b_2()),
                        )
                    })
                    .when(selected, |indicator| {
                        indicator.child(div().size(Space::S8.rems(cx)).rounded_full().bg(
                            if forced {
                                if enabled {
                                    gpui::Hsla::from(crate::colors::overlay_palette(cx).unwrap()[5])
                                } else {
                                    colors.text_disabled
                                }
                            } else {
                                colors.text_accent
                            },
                        ))
                    }),
            )
            .child(Label::new(option.label.clone()).when(!enabled, |label| {
                label.color(if forced {
                    TextColor::Disabled
                } else {
                    TextColor::Muted
                })
            }))
            .when(
                enabled && focus.is_focused(window) && window.last_input_was_keyboard(),
                |element| element.child(crate::checkbox::control_row_focus_ring(cx)),
            );
        match row_control {
            Some(wrap) => wrap(div().child(element)).into_any_element(),
            None => element.into_any_element(),
        }
    }
}

fn forced_indicator_surface(
    fill: gpui::Hsla,
    border: gpui::Hsla,
    width: gpui::Pixels,
) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let radius = bounds.size.height / 2.;
            window.paint_quad(gpui::quad(
                bounds,
                gpui::Corners::all(radius),
                fill,
                width,
                border,
                gpui::BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0()
}
