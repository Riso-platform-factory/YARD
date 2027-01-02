//! Searchable dropdown popup backed by the shared popover and picker.

use super::{Dropdown, LocaleChanged, ensure_locale_global};
use crate::{
    OverlayCloseReason, Picker, PickerEvent, PickerItem, Space, may_restore_overlay_focus,
    menu::{TriggerAnchor, surface_min_width},
    modal_layer::focus_window_overlay_origin,
    popover::{
        FactoryOverlay, PopoverSpec, PopupAlign, PopupAnchor, PopupPlacement, PopupSide,
        close_for_anchor, has_room, is_anchor_open, open_popover, popover_content,
    },
    theming::MenuEscape,
    v_flex,
};
use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Styled, Subscription,
    WeakEntity, Window, px, rems,
};
use std::{cell::Cell, rc::Rc};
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

fn popup_chrome(window: &Window, cx: &App) -> Pixels {
    // Reserve room for the picker's query box, divider, and vertical padding.
    Space::S8.px(window, cx) * 2. + Space::S4.px(window, cx) * 4. + window.line_height() + px(1.) // ui-rules: 1 px divider
}

fn popup_placement(bounds: Bounds<Pixels>, window: &Window, cx: &App) -> (PopupSide, Pixels) {
    let viewport = window.viewport_size();
    let margin = Space::S8.px(window, cx);
    let gap = Space::S2.px(window, cx);
    let room_below = (viewport.height - bounds.bottom() - margin - gap).max(Pixels::ZERO);
    let room_above = (bounds.top() - margin - gap).max(Pixels::ZERO);
    let full_height = rems(18.).to_pixels(window.rem_size()) + popup_chrome(window, cx);
    let (side, side_room) = if room_below >= full_height || room_below >= room_above {
        (PopupSide::Below, room_below)
    } else {
        (PopupSide::Above, room_above)
    };
    let available = side_room.min((viewport.height - margin * 2.).max(Pixels::ZERO));
    (side, available)
}

struct SearchablePopup {
    picker: Entity<Picker>,
    anchor: WeakEntity<TriggerAnchor>,
    origin: FocusHandle,
    confirmed: bool,
    _subscriptions: Vec<Subscription>,
    _activation: Entity<Subscription>,
}

impl SearchablePopup {
    fn close_and_move_focus(&self, forward: bool, window: &mut Window, cx: &mut App) {
        let origin = self.origin.clone();
        close_for_anchor(&self.anchor, window, cx, OverlayCloseReason::Tab);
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
                close_for_anchor(&this.anchor, window, cx, OverlayCloseReason::Escape);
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
    let weak_anchor = anchor.downgrade();
    let Some(on_select) = dropdown.on_select.clone() else {
        return;
    };
    if dropdown.options.is_empty()
        || !has_room(window, cx)
        || is_anchor_open(&weak_anchor, window, cx)
    {
        return;
    }
    let Some(initial_bounds) = anchor.read(cx).get() else {
        return;
    };
    ensure_locale_global(cx);
    let _group = tracing::info_span!("popover-open", id = %dropdown.id).entered();
    let before_trigger = window.focused(cx);
    let (_, initial_available) = popup_placement(initial_bounds, window, cx);
    let list_cap = rems(18.)
        .to_pixels(window.rem_size())
        .min((initial_available - popup_chrome(window, cx)).max(Pixels::ZERO));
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
    let clear_highlight = on_highlight.clone().map(|cb| {
        let cleared = Cell::new(false);
        Rc::new(move |cx: &mut App| {
            if !cleared.replace(true) {
                cb(None, cx);
            }
        })
    });
    let dismiss_on_theme = dropdown.dismiss_on_theme_list_change;
    let current_bounds = {
        let weak_anchor = weak_anchor.clone();
        move |cx: &App| {
            weak_anchor
                .upgrade()
                .and_then(|a| a.read(cx).get())
                .unwrap_or(initial_bounds)
        }
    };
    let spec = PopoverSpec {
        id: "yard-dropdown-search".into(),
        trigger: Some((dropdown.id.clone(), weak_anchor.clone())),
        factory_overlay: FactoryOverlay::Replace,
        origin: Some(trigger.clone()),
        build: Box::new({
            let anchor = weak_anchor.clone();
            let origin = trigger.clone();
            let on_highlight = on_highlight.clone();
            let clear_highlight = clear_highlight.clone();
            move |window, cx, on_dismiss| {
                let picker = cx.new(|cx| {
                    let mut picker = Picker::new(items, window, cx)
                        .label(label)
                        .placeholder(yard_i18n::t(cx, "yard_ui.search"))
                        .max_height(list_cap);
                    if let Some(index) = selected {
                        picker = picker.selected(index);
                    }
                    if let Some(cb) = on_highlight {
                        picker = picker.on_selected(move |index, cx| cb(index, cx));
                    }
                    picker
                });
                let view = cx.new(|cx| {
                    if let Some(clear) = clear_highlight {
                        cx.on_release(move |_: &mut SearchablePopup, cx| clear(cx))
                            .detach();
                    }
                    let confirm = cx.subscribe_in(&picker, window, {
                        let anchor = anchor.clone();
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
                            close_for_anchor(&anchor, window, cx, OverlayCloseReason::Run);
                        }
                    });
                    let mut subscriptions = vec![
                        confirm,
                        window.observe_global::<LocaleChanged>(cx, {
                            let anchor = anchor.clone();
                            move |w, cx| {
                                close_for_anchor(&anchor, w, cx, OverlayCloseReason::LocaleChanged);
                            }
                        }),
                    ];
                    if dismiss_on_theme {
                        subscriptions.push(window.observe_global::<crate::ThemeListChanged>(cx, {
                            let anchor = anchor.clone();
                            move |w, cx| {
                                close_for_anchor(
                                    &anchor,
                                    w,
                                    cx,
                                    OverlayCloseReason::ThemeListChanged,
                                );
                            }
                        }));
                    }
                    // Keep the activation observer in its own entity so closing
                    // synchronously never re-enters SearchablePopup.
                    let activation = cx.new(|cx: &mut Context<Subscription>| {
                        let anchor = anchor.clone();
                        cx.observe_window_activation(window, move |_, window, cx| {
                            if !window.is_window_active() {
                                close_for_anchor(
                                    &anchor,
                                    window,
                                    cx,
                                    OverlayCloseReason::WindowInactive,
                                );
                            }
                        })
                    });
                    SearchablePopup {
                        picker,
                        anchor,
                        origin,
                        confirmed: false,
                        _subscriptions: subscriptions,
                        _activation: activation,
                    }
                });
                popover_content(view, window, cx, on_dismiss)
            }
        }),
        anchor: Rc::new(move |window, cx| {
            has_room(window, cx).then(|| {
                let bounds = current_bounds(cx);
                let (side, _) = popup_placement(bounds, window, cx);
                PopupAnchor {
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
                }
            })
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
            move |reason, surface_focus, window, cx| {
                tracing::debug!(reason = reason.as_str(), "closed popover");
                if let Some(clear) = &clear_highlight {
                    clear(cx);
                }
                if (reason.restores_focus() || reason == OverlayCloseReason::Outside)
                    && may_restore_overlay_focus([&surface_focus], window, cx)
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
    if open_popover(spec, window, cx).is_some()
        && let Some(on_highlight) = &on_highlight
        && let Some(index) = selected
    {
        on_highlight(Some(index), cx);
    }
}
