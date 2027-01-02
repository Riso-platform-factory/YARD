//! Searchable dropdown popup backed by the shared popover and picker.

use super::{Dropdown, LocaleChanged, ensure_locale_global};
use crate::{
    OverlayCloseReason, Picker, PickerEvent, PickerItem, Space, focus_window_overlay_origin,
    may_restore_overlay_focus,
    menu::{TriggerAnchor, surface_min_width},
    popover::{
        FactoryOverlay, PopoverSpec, PopupAlign, PopupAnchor, PopupPlacement, PopupSide,
        close_popover, open_popover, popover_content,
    },
    theming::MenuEscape,
    v_flex,
};
use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Styled, Subscription,
    WeakEntity, Window, WindowId, px, rems,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use yard_keymap::{BindingSource, BindingSpec};

gpui::actions!(
    yard_ui,
    [
        DismissSearchableDropdownTab,
        DismissSearchableDropdownShiftTab
    ]
);

const KEY_CONTEXT: &str = "SearchableDropdown";

pub(super) fn bind_keys(cx: &mut App) {
    yard_keymap::register_bindings(
        cx,
        vec![
            BindingSpec::new(
                "tab",
                Box::new(DismissSearchableDropdownTab),
                Some(KEY_CONTEXT),
                BindingSource::Ui,
            ),
            BindingSpec::new(
                "shift-tab",
                Box::new(DismissSearchableDropdownShiftTab),
                Some(KEY_CONTEXT),
                BindingSource::Ui,
            ),
        ],
    );
}

struct OpenSearchable {
    trigger: FocusHandle,
    surface: FocusHandle,
    anchor: WeakEntity<TriggerAnchor>,
}

#[derive(Default)]
struct OpenSearchables(HashMap<WindowId, OpenSearchable>);
impl Global for OpenSearchables {}

fn open_in<'a>(trigger: &FocusHandle, window: &Window, cx: &'a App) -> Option<&'a OpenSearchable> {
    cx.try_global::<OpenSearchables>()?
        .0
        .get(&window.window_handle().window_id())
        .filter(|entry| &entry.trigger == trigger)
}

fn remove_if_open(window_id: WindowId, surface: &FocusHandle, cx: &mut App) {
    if cx
        .try_global::<OpenSearchables>()
        .and_then(|map| map.0.get(&window_id))
        .is_some_and(|entry| &entry.surface == surface)
    {
        cx.global_mut::<OpenSearchables>().0.remove(&window_id);
    }
}

pub(super) fn is_open(trigger: &FocusHandle, window: &Window, cx: &App) -> bool {
    open_in(trigger, window, cx).is_some()
}

pub(super) fn dismiss(
    trigger: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
    reason: OverlayCloseReason,
) -> bool {
    let Some(surface) = open_in(trigger, window, cx).map(|entry| entry.surface.clone()) else {
        return false;
    };
    close_popover(window, cx, &surface, reason);
    true
}

pub(super) fn dismiss_unmounted(trigger: &FocusHandle, window: &mut Window, cx: &mut App) {
    let surface = open_in(trigger, window, cx)
        .filter(|entry| entry.anchor.upgrade().is_none())
        .map(|entry| entry.surface.clone());
    if let Some(surface) = surface {
        close_popover(window, cx, &surface, OverlayCloseReason::TriggerRemoved);
    }
}

fn popup_placement(bounds: gpui::Bounds<Pixels>, window: &Window, cx: &App) -> (PopupSide, Pixels) {
    let viewport = window.viewport_size();
    let margin = Space::S8.px(window, cx);
    let gap = Space::S2.px(window, cx);
    let room_below = (viewport.height - bounds.bottom() - margin - gap).max(Pixels::ZERO);
    let room_above = (bounds.top() - margin - gap).max(Pixels::ZERO);
    let side = if room_above > room_below {
        PopupSide::Above
    } else {
        PopupSide::Below
    };
    let available = room_below
        .max(room_above)
        .min((viewport.height - margin * 2.).max(Pixels::ZERO));
    (side, available)
}

fn max_list_height(available: Pixels, window: &Window, cx: &App) -> Pixels {
    // Reserve room for the picker's query box, divider, and vertical padding.
    let chrome = Space::S8.px(window, cx) * 2.
        + Space::S4.px(window, cx) * 4.
        + window.line_height()
        + px(1.); // ui-rules: 1 px divider
    rems(18.)
        .to_pixels(window.rem_size())
        .min((available - chrome).max(Pixels::ZERO))
}

struct SearchablePopup {
    picker: Entity<Picker>,
    origin: FocusHandle,
    surface: Rc<RefCell<Option<FocusHandle>>>,
    confirmed: bool,
    _subscriptions: Vec<Subscription>,
    _activation: Entity<Subscription>,
}

impl SearchablePopup {
    fn close(&self, reason: OverlayCloseReason, window: &mut Window, cx: &mut App) {
        if let Some(surface) = self.surface.borrow().clone() {
            close_popover(window, cx, &surface, reason);
        }
    }

    fn close_and_move_focus(&self, forward: bool, window: &mut Window, cx: &mut App) {
        let origin = self.origin.clone();
        self.close(OverlayCloseReason::Tab, window, cx);
        window.on_next_frame(move |window, cx| {
            if origin.is_focused(window) {
                if forward {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
            }
        });
    }
}

impl EventEmitter<DismissEvent> for SearchablePopup {}

impl Focusable for SearchablePopup {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for SearchablePopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .key_context("SearchableDropdown YardOverlay")
            .on_action(cx.listener(|this, _: &MenuEscape, window, cx| {
                this.close(OverlayCloseReason::Escape, window, cx);
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|this, _: &DismissSearchableDropdownTab, window, cx| {
                    this.close_and_move_focus(true, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_action(
                cx.listener(|this, _: &DismissSearchableDropdownShiftTab, window, cx| {
                    this.close_and_move_focus(false, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(self.picker.clone())
    }
}

pub(super) fn open(
    dropdown: &Dropdown,
    anchor: &Entity<TriggerAnchor>,
    trigger: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(on_select) = dropdown.on_select.clone() else {
        return;
    };
    if dropdown.options.is_empty() || is_open(trigger, window, cx) {
        return;
    }
    let Some(initial_bounds) = anchor.read(cx).get() else {
        return;
    };
    ensure_locale_global(cx);
    let _group = tracing::info_span!("popover-open", id = %dropdown.id).entered();
    let window_id = window.window_handle().window_id();
    let before_trigger = window.focused(cx);
    let (_, initial_available) = popup_placement(initial_bounds, window, cx);
    let list_cap = max_list_height(initial_available, window, cx);
    let items: Vec<PickerItem> = dropdown
        .options
        .iter()
        .map(|option| PickerItem::new(option.clone()))
        .collect();
    let label = dropdown.label.clone();
    let selected = dropdown
        .selected
        .filter(|&index| index < dropdown.options.len());
    let on_highlight = dropdown.on_highlight.clone();
    let dismiss_on_theme = dropdown.dismiss_on_theme_list_change;
    let weak_anchor = anchor.downgrade();
    let current_bounds = {
        let weak_anchor = weak_anchor.clone();
        Rc::new(move |cx: &App| {
            weak_anchor
                .upgrade()
                .and_then(|a| a.read(cx).get())
                .unwrap_or(initial_bounds)
        })
    };
    let surface_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::new(RefCell::new(None));
    let picker_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::new(RefCell::new(None));
    let spec = PopoverSpec {
        id: "yard-dropdown-search".into(),
        trigger: Some((dropdown.id.clone(), weak_anchor.clone())),
        factory_overlay: FactoryOverlay::Replace,
        origin: Some(trigger.clone()),
        build: Box::new({
            let origin = trigger.clone();
            let surface_slot = surface_slot.clone();
            let picker_focus_slot = picker_focus_slot.clone();
            let on_highlight = on_highlight.clone();
            move |window, cx, on_dismiss| {
                let picker = cx.new(|cx| {
                    let mut picker = Picker::new(items, window, cx)
                        .label(label)
                        .max_height(list_cap);
                    if let Some(index) = selected {
                        picker = picker.selected(index);
                    }
                    if let Some(on_highlight) = on_highlight {
                        picker = picker.on_selected(move |index, cx| on_highlight(index, cx));
                    }
                    picker
                });
                *picker_focus_slot.borrow_mut() = Some(picker.focus_handle(cx));
                let view = cx.new(|cx| {
                    let surface = surface_slot.clone();
                    let confirm = cx.subscribe_in(&picker, window, {
                        let surface = surface.clone();
                        move |this: &mut SearchablePopup,
                              _,
                              &PickerEvent::Confirmed(index),
                              window,
                              cx| {
                            if this.confirmed {
                                return;
                            }
                            this.confirmed = true;
                            on_select(index, window, cx);
                            if let Some(surface) = surface.borrow().clone() {
                                close_popover(window, cx, &surface, OverlayCloseReason::Run);
                            }
                        }
                    });
                    let mut subscriptions = vec![
                        confirm,
                        window.observe_global::<LocaleChanged>(cx, {
                            let surface = surface.clone();
                            move |window, cx| {
                                if let Some(surface) = surface.borrow().clone() {
                                    close_popover(
                                        window,
                                        cx,
                                        &surface,
                                        OverlayCloseReason::LocaleChanged,
                                    );
                                }
                            }
                        }),
                    ];
                    if dismiss_on_theme {
                        subscriptions.push(window.observe_global::<crate::ThemeListChanged>(cx, {
                            let surface = surface.clone();
                            move |window, cx| {
                                if let Some(surface) = surface.borrow().clone() {
                                    close_popover(
                                        window,
                                        cx,
                                        &surface,
                                        OverlayCloseReason::ThemeListChanged,
                                    );
                                }
                            }
                        }));
                    }
                    // Keep the activation observer in its own entity so closing
                    // synchronously never re-enters SearchablePopup.
                    let activation = cx.new(|cx: &mut Context<Subscription>| {
                        let surface = surface.clone();
                        cx.observe_window_activation(window, move |_, window, cx| {
                            if !window.is_window_active()
                                && let Some(surface) = surface.borrow().clone()
                            {
                                close_popover(
                                    window,
                                    cx,
                                    &surface,
                                    OverlayCloseReason::WindowInactive,
                                );
                            }
                        })
                    });
                    SearchablePopup {
                        picker,
                        origin,
                        surface,
                        confirmed: false,
                        _subscriptions: subscriptions,
                        _activation: activation,
                    }
                });
                popover_content(view, window, cx, on_dismiss)
            }
        }),
        anchor: Rc::new({
            let current_bounds = current_bounds.clone();
            move |window, cx| {
                let bounds = current_bounds(cx);
                let (side, _) = popup_placement(bounds, window, cx);
                Some(PopupAnchor {
                    bounds,
                    hit: bounds,
                    placement: PopupPlacement {
                        side,
                        align: PopupAlign::Start,
                        margin: Space::S8.px(window, cx),
                        gap: Space::S2.px(window, cx),
                        keep_edge: false,
                        round: false,
                    },
                })
            }
        }),
        keep_focus_out: Rc::new({
            let trigger = trigger.clone();
            move |window, _| !window.last_input_was_keyboard() && trigger.is_focused(window)
        }),
        wrap_surface: Rc::new(move |surface, view, initial, window, cx| {
            let viewport = window.viewport_size();
            let margin = Space::S8.px(window, cx);
            let min_width = surface_min_width(window, cx)
                .max(initial.size.width)
                .min((viewport.width - margin * 2.).max(Pixels::ZERO));
            let (_, available) = popup_placement(initial, window, cx);
            surface
                .min_w(min_width)
                .max_h(available)
                .flex()
                .flex_col()
                .child(view)
                .into_any_element()
        }),
        on_close: Rc::new({
            let origin = trigger.clone();
            let on_highlight = dropdown.on_highlight.clone();
            let picker_focus = picker_focus_slot.clone();
            move |reason, surface_focus, window, cx| {
                tracing::debug!(reason = reason.as_str(), "closed popover");
                remove_if_open(window_id, &surface_focus, cx);
                if let Some(on_highlight) = &on_highlight {
                    on_highlight(None, cx);
                }
                let picker_handle = picker_focus.borrow().clone();
                let mut handles = vec![surface_focus];
                handles.extend(picker_handle);
                if (reason.restores_focus() || reason == OverlayCloseReason::Outside)
                    && may_restore_overlay_focus(handles.iter(), window, cx)
                {
                    let previous = if reason == OverlayCloseReason::WindowInactive {
                        before_trigger.as_ref().or(Some(&origin))
                    } else {
                        Some(&origin)
                    };
                    focus_window_overlay_origin(previous, window, cx);
                }
            }
        }),
    };
    let Some(surface_focus) = open_popover(spec, window, cx) else {
        return;
    };
    *surface_slot.borrow_mut() = Some(surface_focus.clone());
    if !cx.has_global::<OpenSearchables>() {
        cx.set_global(OpenSearchables::default());
        cx.on_window_closed(|cx, window| {
            cx.global_mut::<OpenSearchables>().0.remove(&window);
        })
        .detach();
    }
    cx.global_mut::<OpenSearchables>().0.insert(
        window_id,
        OpenSearchable {
            trigger: trigger.clone(),
            surface: surface_focus,
            anchor: weak_anchor,
        },
    );
    if let Some(on_highlight) = &dropdown.on_highlight
        && let Some(index) = selected
    {
        on_highlight(Some(index), cx);
    }
}
