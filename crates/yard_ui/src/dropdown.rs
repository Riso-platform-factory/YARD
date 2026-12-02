//! Uses Zed's context menu and button at revision ddb90e5 (GPL-3.0-or-later).

use crate::{Icon, IconName, IconSize, TextColor, button::button_content};
use gpui::{
    Anchor, App, Bounds, DismissEvent, ElementId, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce, Role,
    SharedString, Styled, Subscription, Window, anchored, deferred, div, point, px,
};
use std::{cell::RefCell, rc::Rc};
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
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    on_select: Option<OnSelect>,
    dismiss_on_theme_list_change: bool,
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
            label: label.into(),
            options,
            selected,
            on_select: None,
            dismiss_on_theme_list_change: false,
        }
    }

    /// Closes the popup when the available themes change.
    pub fn dismiss_on_theme_list_change(mut self, enabled: bool) -> Self {
        self.dismiss_on_theme_list_change = enabled;
        self
    }

    pub fn on_select(mut self, callback: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(callback));
        self
    }
}

#[derive(Default)]
struct Popup {
    trigger_bounds: Option<Bounds<Pixels>>,
    open: Option<OpenMenu>,
}

struct OpenMenu {
    view: Entity<ui::ContextMenu>,
    _dismiss: Subscription,
}

impl Popup {
    fn dismiss(&mut self, window: &mut Window) -> bool {
        if self.open.take().is_some() {
            window.refresh();
            true
        } else {
            false
        }
    }
}

impl Dropdown {
    fn open_menu(
        &self,
        popup: &Rc<RefCell<Popup>>,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(on_select) = self.on_select.as_ref() else {
            return;
        };
        if self.options.is_empty() || popup.borrow().open.is_some() {
            return;
        }
        let previous_focus = window.focused(cx);
        if !cx.has_global::<LocaleChanged>() {
            cx.default_global::<LocaleChanged>();
            yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
        }
        let width = (window.viewport_size().width - px(16.))
            .max(px(1.))
            .min(window.rem_size() * 20.);
        // TODO(context-menu): move Dropdown onto yard_ui::Menu, which also closes its icon and scroll TODOs.
        let menu = ui::ContextMenu::build(window, cx, |menu, window, cx| {
            let language = cx.observe_global::<LocaleChanged>(|_, cx| cx.emit(DismissEvent));
            let theme_list = self.dismiss_on_theme_list_change.then(|| {
                cx.observe_global::<crate::ThemeListChanged>(|_, cx| cx.emit(DismissEvent))
            });
            cx.on_release(move |_, _| drop((language, theme_list)))
                .detach();
            let mut menu = menu.fixed_width(width.into());
            for (index, option) in self.options.iter().enumerate() {
                let on_select = on_select.clone();
                // TODO(icon-registry): the open list's checkmark keeps Zed's default shape, outside product icon themes. Drawing the list in yard_ui unblocks it.
                menu = menu.toggleable_entry(
                    option.clone(),
                    self.selected == Some(index),
                    ui::IconPosition::Start,
                    None,
                    move |window, cx| on_select(index, window, cx),
                );
            }
            // TODO(settings-ui): Scroll the keyboard selection into view in long menus. Update Zed once its context menu scrolls the selected row into view.
            menu.select_toggled_or_first(window, cx);
            menu
        });
        let dismiss = window.subscribe(&menu, cx, {
            let popup = Rc::downgrade(popup);
            move |menu, _: &DismissEvent, window, cx| {
                if let Some(popup) = popup.upgrade()
                    && popup.borrow_mut().dismiss(window)
                    && menu.focus_handle(cx).contains_focused(window, cx)
                    && let Some(previous_focus) = &previous_focus
                {
                    previous_focus.focus(window, cx);
                }
            }
        });
        let menu_focus = menu.focus_handle(cx);
        let menu_id = menu.entity_id();
        popup.borrow_mut().open = Some(OpenMenu {
            view: menu,
            _dismiss: dismiss,
        });
        // Keep keys routed to the trigger while the deferred menu mounts.
        trigger.focus(window, cx);
        window.refresh();

        let popup = Rc::downgrade(popup);
        let trigger = trigger.clone();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                // The current opening and its menu must both still be mounted.
                let still_open = popup.upgrade().is_some_and(|popup| {
                    popup
                        .borrow()
                        .open
                        .as_ref()
                        .is_some_and(|open| open.view.entity_id() == menu_id)
                });
                if still_open
                    && trigger.is_focused(window)
                    && window.is_action_available_in(&DismissDropdownOnTab, &menu_focus)
                {
                    menu_focus.focus(window, cx);
                }
            });
        });
    }
}

impl RenderOnce for Dropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!(id = %self.id, options = self.options.len(), "rendering dropdown");
        let id = self.id.clone();
        let selected = self
            .selected
            .and_then(|index| self.options.get(index))
            .cloned();
        let enabled = !self.options.is_empty() && self.on_select.is_some();
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            crate::button::control_focus(&id, window, cx),
            enabled,
            window,
            cx,
        );
        let popup = window
            .use_keyed_state((id.clone(), "popup"), cx, |_, _| {
                Rc::new(RefCell::new(Popup::default()))
            })
            .read(cx)
            .clone();
        let (bounds, menu) = {
            let popup = popup.borrow();
            (
                popup.trigger_bounds,
                popup.open.as_ref().map(|open| open.view.clone()),
            )
        };
        let expanded = menu.is_some();
        let label = self.label.clone();
        let open = Rc::new({
            let popup = popup.clone();
            let focus = focus.clone();
            move |window: &mut Window, cx: &mut App| self.open_menu(&popup, &focus, window, cx)
        });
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
            .aria_label(label)
            .aria_value(selected.unwrap_or_default())
            .aria_expanded(expanded)
            .child(content)
            .track_focus(&focus)
            .disabled(!enabled)
            .on_click({
                let open = open.clone();
                move |_, window, cx| {
                    if !expanded {
                        open(window, cx);
                    }
                }
            })
            .on_a11y_action(gpui::accesskit::Action::Expand, move |_, window, cx| {
                open(window, cx)
            })
            .on_a11y_action(gpui::accesskit::Action::Collapse, {
                let popup = popup.clone();
                let focus = focus.clone();
                move |_, window, cx| {
                    if popup.borrow_mut().dismiss(window) {
                        focus.focus(window, cx);
                    }
                }
            });
        // Match the popover's anchor gap and window margin.
        let gap = window.rem_size() * 0.625;
        let drawn_menu = bounds.and(menu.as_ref()).map(Entity::entity_id);
        let popup_view = menu.zip(bounds).map(|(menu, bounds)| {
            deferred(
                anchored()
                    .attach(bounds, Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .offset(point(gap, gap))
                    .child(div().occlude().child(menu)),
            )
            .with_priority(1)
        });
        div()
            .on_children_prepainted({
                let popup = popup.clone();
                move |children, _, _| {
                    popup.borrow_mut().trigger_bounds = children.first().copied();
                    toolbar.position(&children);
                }
            })
            .id((id.clone(), "dropdown"))
            .relative()
            .key_context("Dropdown")
            .capture_any_mouse_down({
                let popup = popup.clone();
                let focus = focus.clone();
                move |event, window, cx| {
                    // Consume the press before the trigger can queue a click that
                    // would reopen a menu dismissed before the next render.
                    if event.button == MouseButton::Left && popup.borrow_mut().dismiss(window) {
                        focus.focus(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
            })
            .on_mouse_down_out({
                let popup = popup.clone();
                move |_, window, _| {
                    // The menu in the rendered frame handles its own outside clicks.
                    // The trigger handles a new opening until its menu is drawn.
                    let mut popup = popup.borrow_mut();
                    if popup
                        .open
                        .as_ref()
                        .is_some_and(|open| Some(open.view.entity_id()) != drawn_menu)
                    {
                        popup.dismiss(window);
                    }
                }
            })
            .on_action({
                let popup = popup.clone();
                let focus = focus.clone();
                move |_: &DismissDropdownOnTab, window, cx| {
                    if popup.borrow_mut().dismiss(window) {
                        focus.focus(window, cx);
                    } else {
                        cx.propagate();
                    }
                }
            })
            .on_action({
                let focus = focus.clone();
                move |_: &DismissOpeningDropdown, window, cx| {
                    let opening = popup.borrow().open.as_ref().is_some_and(|open| {
                        !open.view.focus_handle(cx).contains_focused(window, cx)
                    });
                    if opening && popup.borrow_mut().dismiss(window) {
                        focus.focus(window, cx);
                    } else {
                        cx.propagate();
                    }
                }
            })
            .debug_selector(|| id.to_string())
            .child(crate::button::with_focus_ring(trigger, &focus, window, cx))
            .children(popup_view)
    }
}
