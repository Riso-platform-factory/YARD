//! A dropdown trigger backed by the shared menu surface.

use crate::button::TooltipBuilder;
use crate::{
    Icon, IconName, IconSize, Menu, OverlayCloseReason, TextColor, button::button_content,
    menu::DropdownAnchor,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyView, App, ElementId, Entity, FocusHandle, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, RenderOnce, Role, SharedString, Styled, Window, accesskit::Action,
    div,
};
use std::{cell::Cell, rc::Rc};
use ui::{ButtonCommon, Clickable, Disableable};

gpui::actions!(yard_ui, [DismissDropdownOnTab, DismissOpeningDropdown]);

pub(crate) fn bind_keys(cx: &mut App) {
    use yard_keymap::{BindingSource, BindingSpec};
    let keys: [(&str, Box<dyn gpui::Action>); 3] = [
        ("tab", Box::new(DismissDropdownOnTab)),
        ("shift-tab", Box::new(DismissDropdownOnTab)),
        ("escape", Box::new(DismissOpeningDropdown)),
    ];
    let specs = keys
        .into_iter()
        .map(|(keys, action)| BindingSpec::new(keys, action, Some("Dropdown"), BindingSource::Ui))
        .collect();
    yard_keymap::register_bindings(cx, specs);
}

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Default)]
struct LocaleChanged;
impl Global for LocaleChanged {}

/// A named dropdown that reports the index of the chosen option.
#[derive(IntoElement)]
pub struct Dropdown {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    on_select: Option<OnSelect>,
    disabled: bool,
    dismiss_on_theme_list_change: bool,
    initially_open: bool,
    description: Option<SharedString>,
    invalid: bool,
    focus: Option<FocusHandle>,
}

impl Dropdown {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: Vec<SharedString>,
        selected: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            tooltip: None,
            label: label.into(),
            options,
            selected,
            on_select: None,
            disabled: false,
            dismiss_on_theme_list_change: false,
            initially_open: false,
            description: None,
            invalid: false,
            focus: None,
        }
    }

    /// Disables the trigger even when it has options and a selection handler.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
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
    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    /// Closes the popup when the available themes change.
    pub fn dismiss_on_theme_list_change(mut self, enabled: bool) -> Self {
        self.dismiss_on_theme_list_change = enabled;
        self
    }

    /// Opens the enabled dropdown after its trigger is first laid out.
    pub fn initially_open(mut self) -> Self {
        self.initially_open = true;
        self
    }

    pub fn on_select(mut self, callback: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(callback));
        self
    }
}

impl Dropdown {
    fn open_menu(
        &self,
        anchor: &Entity<DropdownAnchor>,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(on_select) = &self.on_select else {
            return;
        };
        if self.options.is_empty() || Menu::dropdown_is_open(trigger, window, cx) {
            return;
        }
        if !cx.has_global::<LocaleChanged>() {
            cx.default_global::<LocaleChanged>();
            yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
        }
        let mut dismiss = vec![window.observe_global::<LocaleChanged>(cx, {
            let trigger = trigger.clone();
            move |window, cx| {
                Menu::dismiss_dropdown(&trigger, window, cx, OverlayCloseReason::LocaleChanged);
            }
        })];
        if self.dismiss_on_theme_list_change {
            dismiss.push(window.observe_global::<crate::ThemeListChanged>(cx, {
                let trigger = trigger.clone();
                move |window, cx| {
                    Menu::dismiss_dropdown(
                        &trigger,
                        window,
                        cx,
                        OverlayCloseReason::ThemeListChanged,
                    );
                }
            }));
        }
        let menu = self.options.iter().enumerate().fold(
            Menu::new(self.id.clone()),
            |menu, (index, option)| {
                let on_select = on_select.clone();
                menu.check(
                    option.clone(),
                    self.selected == Some(index),
                    move |window, cx| {
                        on_select(index, window, cx);
                    },
                )
            },
        );
        menu.open_dropdown(trigger, anchor, dismiss, window, cx);
    }
}

impl RenderOnce for Dropdown {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tooltip = self.tooltip.take();
        tracing::trace!(id = %self.id, options = self.options.len(), "rendering dropdown");
        let id = self.id.clone();
        let selected = self
            .selected
            .and_then(|index| self.options.get(index))
            .cloned();
        let enabled = !self.disabled && !self.options.is_empty() && self.on_select.is_some();
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.focus
                .clone()
                .unwrap_or_else(|| crate::button::control_focus(&id, window, cx)),
            enabled,
            window,
            cx,
        );
        let bounds = window.use_keyed_state((id.clone(), "bounds"), cx, {
            let focus = focus.clone();
            move |window, cx| {
                let handle = window.window_handle();
                cx.on_release(move |_: &mut DropdownAnchor, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            Menu::dismiss_unmounted_dropdown(&focus, window, cx);
                        });
                    });
                })
                .detach();
                Cell::new(None)
            }
        });
        let expanded = Menu::dropdown_is_open(&focus, window, cx);
        let label = self.label.clone();
        let initially_open = self.initially_open;
        let description = self.description.clone();
        let invalid = self.invalid;
        let open = Rc::new({
            let bounds = bounds.clone();
            let focus = focus.clone();
            move |window: &mut Window, cx: &mut App| self.open_menu(&bounds, &focus, window, cx)
        });
        if enabled && initially_open {
            let open = open.clone();
            super::menu::open_on_mount(id.clone(), window, cx, move |window, cx| open(window, cx));
        }
        let (label_color, icon_color) = if enabled {
            (ui::Color::Default, TextColor::Default)
        } else {
            (ui::Color::Disabled, TextColor::Disabled)
        };
        let content = button_content(
            selected
                .clone()
                .unwrap_or_else(|| yard_i18n::t(cx, "yard_ui.select")),
            label_color,
            None,
            Some(
                Icon::new(IconName::ChevronDown)
                    .size(IconSize::XSmall)
                    .color(icon_color),
            ),
            cx,
        );
        let trigger = ui::ButtonLike::new(id.clone())
            .aria_role(Role::ComboBox)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .aria_label(label)
            .when_some(description, |control, description| {
                control.aria_description(description)
            })
            .aria_value(selected.unwrap_or_default())
            .aria_expanded(expanded)
            .child(content)
            .track_focus(&focus)
            .disabled(!enabled)
            .when(enabled, |trigger| {
                let focus = focus.clone();
                trigger
                    .on_click({
                        let open = open.clone();
                        move |_, window, cx| {
                            if !expanded {
                                open(window, cx);
                            }
                        }
                    })
                    .on_a11y_action(Action::Expand, move |_, window, cx| open(window, cx))
                    .on_a11y_action(Action::Collapse, move |_, window, cx| {
                        if Menu::dismiss_dropdown(&focus, window, cx, OverlayCloseReason::Collapse)
                        {
                            focus.focus(window, cx);
                        }
                    })
            });
        let mut trigger = trigger.render(window, cx).into_element();
        if let Some(palette) = crate::forced_colors::active_palette(cx)
            && let Some(root) = crate::button::stateful_div_mut(&mut trigger, "dropdown", cx)
        {
            crate::button::style_forced_button(
                crate::ButtonStyle::Subtle,
                !enabled,
                expanded,
                palette,
                cx,
            )(root);
        }
        let trigger = crate::a11y_producer::produce(trigger, move |_, node, _, _| {
            if !enabled {
                node.set_disabled();
                node.remove_action(Action::Expand);
                node.remove_action(Action::Collapse);
            }
            if invalid {
                node.set_invalid(gpui::accesskit::Invalid::True);
            }
            Vec::new()
        });
        let popup_view = Menu::render_dropdown(&focus, window, cx);
        div()
            .on_children_prepainted({
                let bounds = bounds.clone();
                move |children, window, cx| {
                    let anchor = children.first().copied();
                    let previous = bounds.read(cx).replace(anchor);
                    if expanded && anchor != previous {
                        // The overlay was built before layout published the new anchor.
                        window.defer(cx, |window, _| window.refresh());
                    }
                    toolbar.position(&children);
                }
            })
            .id((id.clone(), "dropdown"))
            .relative()
            .key_context("Dropdown")
            .on_action({
                let focus = focus.clone();
                move |_: &DismissDropdownOnTab, window, cx| {
                    if !Menu::dismiss_dropdown(&focus, window, cx, OverlayCloseReason::Tab) {
                        cx.propagate();
                    }
                }
            })
            .on_action({
                let focus = focus.clone();
                move |_: &DismissOpeningDropdown, window, cx| {
                    if !Menu::dismiss_dropdown(&focus, window, cx, OverlayCloseReason::Escape) {
                        cx.propagate();
                    }
                }
            })
            .capture_any_mouse_down({
                let focus = focus.clone();
                move |event, window, cx| {
                    if event.button == MouseButton::Left
                        && bounds
                            .read(cx)
                            .get()
                            .is_some_and(|anchor| anchor.contains(&event.position))
                        && Menu::dismiss_dropdown(&focus, window, cx, OverlayCloseReason::Toggle)
                    {
                        focus.focus(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
            })
            .debug_selector(|| id.to_string())
            .child(crate::button::with_focus_ring(trigger, &focus, window, cx))
            .children(popup_view)
    }
}
