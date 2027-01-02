//! A dropdown trigger backed by the shared menu or searchable popover surface.

mod searchable;

use crate::button::TooltipBuilder;
use crate::{
    Icon, IconName, IconSize, Menu, OverlayCloseReason, TextColor,
    button::button_content,
    menu::{TriggerAnchor, update_trigger_anchor, use_trigger_anchor},
    popover,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AnyView, App, ElementId, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, MouseButton, ParentElement, RenderOnce, Role, SharedString, Styled, WeakEntity,
    Window, accesskit::Action, div,
};
use std::rc::Rc;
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
    searchable::bind_keys(cx);
}

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnHighlight = Rc<dyn Fn(Option<usize>, &mut App)>;

#[derive(Default)]
struct LocaleChanged;
impl Global for LocaleChanged {}

fn ensure_locale_global(cx: &mut App) {
    if !cx.has_global::<LocaleChanged>() {
        cx.default_global::<LocaleChanged>();
        yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
    }
}

#[derive(Clone, Copy)]
enum DropdownPopup {
    Menu,
    Searchable,
}

impl DropdownPopup {
    fn open(
        self,
        dropdown: &Dropdown,
        anchor: &Entity<TriggerAnchor>,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Menu => dropdown.open_menu(anchor, trigger, window, cx),
            Self::Searchable => searchable::open(dropdown, anchor, trigger, window, cx),
        }
    }

    fn is_open(
        self,
        trigger: &FocusHandle,
        anchor: &WeakEntity<TriggerAnchor>,
        window: &Window,
        cx: &App,
    ) -> bool {
        match self {
            Self::Menu => Menu::dropdown_is_open(trigger, window, cx),
            Self::Searchable => popover::is_anchor_open(anchor, window, cx),
        }
    }

    fn dismiss(
        self,
        trigger: &FocusHandle,
        anchor: &WeakEntity<TriggerAnchor>,
        window: &mut Window,
        cx: &mut App,
        reason: OverlayCloseReason,
    ) -> bool {
        match self {
            Self::Menu => Menu::dismiss_dropdown(trigger, window, cx, reason),
            Self::Searchable => popover::close_for_anchor(anchor, window, cx, reason),
        }
    }

    fn dismiss_unmounted(self, trigger: &FocusHandle, window: &mut Window, cx: &mut App) {
        match self {
            Self::Menu => Menu::dismiss_unmounted_dropdown(trigger, window, cx),
            Self::Searchable => popover::dismiss_unmounted(window, cx),
        }
    }

    fn render_standalone(
        self,
        trigger: &FocusHandle,
        anchor: &WeakEntity<TriggerAnchor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        match self {
            Self::Menu => Menu::render_dropdown(trigger, window, cx),
            Self::Searchable => {
                if crate::modal_layer::window_overlay_root(window, cx).is_some() {
                    return None;
                }
                self.is_open(trigger, anchor, window, cx)
                    .then(|| crate::modal_layer::render_window_overlay(window, cx))
            }
        }
    }
}

/// A named dropdown that reports the index of the chosen option.
#[derive(IntoElement)]
pub struct Dropdown {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    on_select: Option<OnSelect>,
    on_highlight: Option<OnHighlight>,
    popup: DropdownPopup,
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
            on_highlight: None,
            popup: DropdownPopup::Menu,
            disabled: false,
            dismiss_on_theme_list_change: false,
            initially_open: false,
            description: None,
            invalid: false,
            focus: None,
        }
    }

    /// Shows a searchable picker in a popover when the dropdown opens.
    pub fn searchable(mut self) -> Self {
        self.popup = DropdownPopup::Searchable;
        self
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

    pub fn on_highlight(mut self, callback: impl Fn(Option<usize>, &mut App) + 'static) -> Self {
        self.on_highlight = Some(Rc::new(callback));
        self
    }
}

impl Dropdown {
    fn open_menu(
        &self,
        anchor: &Entity<TriggerAnchor>,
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
        ensure_locale_global(cx);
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
        menu.open_dropdown(
            trigger,
            anchor,
            dismiss,
            self.on_highlight.clone(),
            window,
            cx,
        );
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
        let popup = self.popup;
        let bounds = use_trigger_anchor(&id, window, cx, {
            let focus = focus.clone();
            move |window, cx| {
                popup.dismiss_unmounted(&focus, window, cx);
            }
        });
        let weak_bounds = bounds.downgrade();
        let expanded = popup.is_open(&focus, &weak_bounds, window, cx);
        let label = self.label.clone();
        let initially_open = self.initially_open;
        let description = self.description.clone();
        let invalid = self.invalid;
        let open = Rc::new({
            let bounds = bounds.clone();
            let focus = focus.clone();
            move |window: &mut Window, cx: &mut App| popup.open(&self, &bounds, &focus, window, cx)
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
                    .on_a11y_action(Action::Collapse, {
                        let weak_bounds = weak_bounds.clone();
                        move |_, window, cx| {
                            if popup.dismiss(
                                &focus,
                                &weak_bounds,
                                window,
                                cx,
                                OverlayCloseReason::Collapse,
                            ) {
                                focus.focus(window, cx);
                            }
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
        let popup_view = popup.render_standalone(&focus, &weak_bounds, window, cx);
        div()
            .on_children_prepainted({
                let bounds = bounds.clone();
                move |children, window, cx| {
                    update_trigger_anchor(&bounds, children.first().copied(), expanded, window, cx);
                    toolbar.position(&children);
                }
            })
            .id((id.clone(), "dropdown"))
            .relative()
            .key_context("Dropdown")
            .on_action({
                let focus = focus.clone();
                let weak_bounds = weak_bounds.clone();
                move |_: &DismissDropdownOnTab, window, cx| {
                    if !popup.dismiss(&focus, &weak_bounds, window, cx, OverlayCloseReason::Tab) {
                        cx.propagate();
                    }
                }
            })
            .on_action({
                let focus = focus.clone();
                let weak_bounds = weak_bounds.clone();
                move |_: &DismissOpeningDropdown, window, cx| {
                    if !popup.dismiss(&focus, &weak_bounds, window, cx, OverlayCloseReason::Escape)
                    {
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
                        && popup.dismiss(
                            &focus,
                            &weak_bounds,
                            window,
                            cx,
                            OverlayCloseReason::Toggle,
                        )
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
