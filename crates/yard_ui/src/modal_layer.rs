//! Adapts Zed's `workspace` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Space, h_flex, v_flex};
use gpui::{
    AnyView, App, AppContext, Context, DismissEvent, ElementId, Entity, FocusHandle,
    InteractiveElement, IntoElement, ManagedView, MouseButton, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder,
};
use theme::ActiveTheme;

/// Reason a modal was closed by or through [`ModalLayer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalHideReason {
    DismissEvent,
    Escape,
    ClickOutside,
    HideModal,
    Toggle,
    Replaced,
}

impl ModalHideReason {
    fn asks_for_consent(self) -> bool {
        match self {
            Self::Escape | Self::ClickOutside | Self::Toggle | Self::Replaced => true,
            Self::DismissEvent | Self::HideModal => false,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::DismissEvent => "dismiss-event",
            Self::Escape => "escape",
            Self::ClickOutside => "click-outside",
            Self::HideModal => "hide-modal",
            Self::Toggle => "toggle",
            Self::Replaced => "replaced",
        }
    }
}

/// A view that can be shown inside [`ModalLayer`].
pub trait ModalView: ManagedView {
    /// Called exactly once, after the current update, when this view is removed
    /// from the active modal layer in a window that stays open. If the window
    /// closes before the deferred call runs, this hook is skipped; views must
    /// not rely on it for window-close cleanup.
    fn on_hide(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Return true to allow dismissal, or open a prompt, return false and emit
    /// `DismissEvent` on confirmation. This hook runs during the layer's update,
    /// so it must not call `hide_modal` or `toggle_modal`.
    fn on_before_dismiss(
        &mut self,
        _reason: ModalHideReason,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        true
    }

    fn dims_background(&self) -> bool {
        false
    }
}

trait ModalViewHandle {
    fn on_before_dismiss(&self, reason: ModalHideReason, window: &mut Window, cx: &mut App)
    -> bool;
    fn on_hide(&self, window: &mut Window, cx: &mut App);
    fn view(&self) -> AnyView;
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn subscribe_dismiss(&self, window: &mut Window, cx: &mut Context<ModalLayer>) -> Subscription;
    fn dims_background(&self, cx: &App) -> bool;
}

impl<V: ModalView> ModalViewHandle for Entity<V> {
    fn on_before_dismiss(
        &self,
        reason: ModalHideReason,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.update(cx, |modal, cx| modal.on_before_dismiss(reason, window, cx))
    }

    fn on_hide(&self, window: &mut Window, cx: &mut App) {
        // A modal can hide itself from inside its own update. Keep the outgoing
        // entity alive until its lease is returned after the current update.
        // The hook runs exactly once if the window stays open; closing it before
        // the deferred call runs skips the hook, so it cannot do window-close cleanup.
        let modal = self.clone();
        let span = tracing::Span::current();
        window.defer(cx, move |window, cx| {
            let _group = span.entered();
            modal.update(cx, |modal, cx| modal.on_hide(window, cx));
        });
    }

    fn view(&self) -> AnyView {
        self.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }

    fn subscribe_dismiss(&self, window: &mut Window, cx: &mut Context<ModalLayer>) -> Subscription {
        cx.subscribe_in(self, window, |this, _, _: &DismissEvent, window, cx| {
            this.hide_modal(ModalHideReason::DismissEvent, window, cx);
        })
    }

    fn dims_background(&self, cx: &App) -> bool {
        self.read(cx).dims_background()
    }
}

struct ActiveModal {
    name: &'static str,
    modal: Box<dyn ModalViewHandle>,
    _subscription: Subscription,
    previous_focus_handle: Option<FocusHandle>,
    focus_handle: FocusHandle,
    end_focus_handle: FocusHandle,
}

/// A window layer that shows at most one modal view at a time.
pub struct ModalLayer {
    active_modal: Option<ActiveModal>,
    focus_fallback: Option<FocusHandle>,
}

impl Default for ModalLayer {
    fn default() -> Self {
        Self::new()
    }
}

fn short_type_name<V>() -> &'static str {
    let full = std::any::type_name::<V>();
    full.rsplit("::").next().unwrap_or(full)
}

impl ModalLayer {
    pub fn new() -> Self {
        Self {
            active_modal: None,
            focus_fallback: None,
        }
    }

    /// Sets the window root to focus when the previous target has disappeared.
    pub fn with_focus_fallback(mut self, root: &FocusHandle) -> Self {
        self.focus_fallback = Some(root.clone());
        self
    }

    /// Opens immediately if empty or waits until the current update ends to
    /// ask the then-active modal to close or yield to a different type.
    /// A modal may call this during its own update, but `build` runs during the
    /// layer's update and must not call `hide_modal` or `toggle_modal`.
    pub fn toggle_modal<V, B>(&mut self, window: &mut Window, cx: &mut Context<Self>, build: B)
    where
        V: ModalView,
        B: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    {
        if self.active_modal.is_some() {
            cx.defer_in(window, move |layer, window, cx| {
                layer.toggle_now(window, cx, build);
            });
        } else {
            self.toggle_now(window, cx, build);
        }
    }

    fn toggle_now<V: ModalView>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) {
        let previous_focus_handle = if let Some(active_modal) = &self.active_modal {
            let should_close = active_modal.modal.view().downcast::<V>().is_ok();
            let previous = active_modal.previous_focus_handle.clone();
            let reason = if should_close {
                ModalHideReason::Toggle
            } else {
                ModalHideReason::Replaced
            };
            if !self.hide_modal(reason, window, cx) || should_close {
                return;
            }
            previous
        } else {
            close_window_overlay(window, cx, "modal");
            window_overlay_origin(window, cx)
        };
        let name = short_type_name::<V>();
        let _group = tracing::info_span!("modal-show", modal = name).entered();
        let new_modal = cx.new(|cx| build(window, cx));
        self.show_modal(Box::new(new_modal), name, previous_focus_handle, window, cx);
    }

    fn show_modal(
        &mut self,
        modal: Box<dyn ModalViewHandle>,
        name: &'static str,
        previous_focus_handle: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = cx.focus_handle();
        let modal_focus_handle = modal.focus_handle(cx);
        let dismiss_subscription = modal.subscribe_dismiss(window, cx);
        self.active_modal = Some(ActiveModal {
            name,
            modal,
            _subscription: dismiss_subscription,
            previous_focus_handle,
            focus_handle: focus_handle.clone(),
            end_focus_handle: cx.focus_handle().tab_index(1),
        });
        cx.defer_in(window, move |layer, window, cx| {
            // A later toggle in the same update may already have closed it.
            if layer
                .active_modal
                .as_ref()
                .is_some_and(|active| active.focus_handle == focus_handle)
            {
                window.focus(&modal_focus_handle, cx);
            }
        });
        cx.notify();
    }

    /// Runs immediately and returns whether a modal closed, leaving any
    /// deferred `toggle_modal` to run at the end of this update.
    /// Inside the modal's own update, never use a reason that asks for consent.
    pub fn hide_modal(
        &mut self,
        reason: ModalHideReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(active) = &self.active_modal
            && reason.asks_for_consent()
            && !active.modal.on_before_dismiss(reason, window, cx)
        {
            tracing::info!(
                modal = active.name,
                reason = reason.as_str(),
                "modal kept open"
            );
            return false;
        }
        let Some(active_modal) = self.active_modal.take() else {
            return false;
        };
        let _group = tracing::info_span!(
            "modal-hide",
            modal = active_modal.name,
            reason = reason.as_str(),
        )
        .entered();
        active_modal.modal.on_hide(window, cx);
        let had_overlay = cx.try_global::<WindowOverlays>().is_some_and(|overlays| {
            overlays
                .active
                .contains_key(&window.window_handle().window_id())
        });
        let restore = had_overlay
            || reason == ModalHideReason::ClickOutside
            || active_modal.focus_handle.contains_focused(window, cx);
        if had_overlay {
            close_window_overlay(window, cx, "modal");
        }
        if restore {
            if let Some(previous_focus) = active_modal.previous_focus_handle.filter(|previous| {
                self.focus_fallback
                    .as_ref()
                    .is_none_or(|root| root.contains(previous, window))
            }) {
                previous_focus.focus(window, cx);
                tracing::debug!("focus restored");
            } else if let Some(root) = &self.focus_fallback {
                root.focus(window, cx);
                tracing::debug!("focus fell back to shell");
            }
        }
        cx.notify();
        true
    }

    /// Traverses an open modal, returning whether it handled the request.
    pub fn move_focus(&self, forward: bool, window: &mut Window, cx: &mut App) -> bool {
        let Some(active) = &self.active_modal else {
            return false;
        };
        let (direction, edge, step) = if forward {
            (
                "next",
                &active.focus_handle,
                Window::focus_next as fn(&mut Window, &mut App),
            )
        } else {
            (
                "previous",
                &active.end_focus_handle,
                Window::focus_prev as _,
            )
        };
        let inside = |window: &Window, cx: &App| active.focus_handle.contains_focused(window, cx);
        let mut stepped = false;
        if let Some((handles, origin)) = focused_window_overlay(window, cx) {
            let before = window.focused(cx);
            step(window, cx);
            if window.focused(cx) != before
                && handles
                    .iter()
                    .any(|handle| handle.contains_focused(window, cx))
            {
                tracing::trace!(modal = active.name, direction, "modal overlay focus moved");
                return true;
            }
            close_window_overlay(window, cx, "focus-out");
            if let Some(origin) =
                origin.filter(|origin| active.focus_handle.contains(origin, window))
            {
                origin.focus(window, cx);
                step(window, cx);
            }
            stepped = true;
        }
        if !stepped && inside(window, cx) {
            step(window, cx);
        }
        let wrapped = !inside(window, cx);
        if wrapped {
            edge.focus(window, cx);
            step(window, cx);
        }
        if !inside(window, cx) || edge.is_focused(window) {
            active.modal.focus_handle(cx).focus(window, cx);
        }
        tracing::trace!(modal = active.name, direction, wrapped, "modal focus moved");
        true
    }

    /// Chooses a mounted modal ancestor when a focused control is removed.
    pub fn focus_target_on_loss(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let active = self.active_modal.as_ref()?;
        Some(
            window
                .focus_lost_restore_target(cx)
                .filter(|focus| active.focus_handle.contains(focus, window))
                .unwrap_or_else(|| active.focus_handle.clone()),
        )
    }

    pub fn has_active_modal(&self) -> bool {
        self.active_modal.is_some()
    }
}

impl Render for ModalLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(fallback) = self
            .active_modal
            .as_ref()
            .map(|modal| &modal.focus_handle)
            .or(self.focus_fallback.as_ref())
        {
            window_overlays(cx)
                .fallback
                .insert(window.window_handle().window_id(), fallback.downgrade());
        } else if cx.has_global::<WindowOverlays>() {
            cx.global_mut::<WindowOverlays>()
                .fallback
                .remove(&window.window_handle().window_id());
        }
        let Some(active_modal) = &self.active_modal else {
            return div().into_any_element();
        };
        let dimmed = active_modal.modal.dims_background(cx);
        let viewport = window.viewport_size();
        let margin = Space::S16.px(window, cx);
        let top = (window.rem_size() * 5.).min(viewport.height / 6.);
        tracing::trace!(modal = active_modal.name, dimmed, "rendering modal layer",);

        div()
            .absolute()
            .size_full()
            .inset_0()
            .occlude()
            .when(dimmed, |this| {
                let mut background = cx.theme().colors().elevated_surface_background;
                background.fade_out(0.2);
                this.bg(background)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.hide_modal(ModalHideReason::ClickOutside, window, cx);
                }),
            )
            .child(
                v_flex()
                    .h(gpui::Pixels::ZERO)
                    .top(top)
                    .items_center()
                    .id(ElementId::View(cx.entity_id()))
                    .role(Role::Group)
                    .key_context("ModalLayer")
                    // Reserve the last top-level tab path for the modal. Nested
                    // content stays under its first branch, before the end marker.
                    .tab_index(isize::MAX)
                    .tab_stop(false)
                    .tab_group()
                    .track_focus(&active_modal.focus_handle)
                    .child(
                        h_flex()
                            .items_stretch()
                            .max_w((viewport.width - margin * 2.).max(gpui::Pixels::ZERO))
                            .max_h((viewport.height - top - margin).max(gpui::Pixels::ZERO))
                            .tab_group()
                            .occlude()
                            .child(active_modal.modal.view())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        div()
                            .id("modal-focus-end")
                            .role(Role::Group)
                            .track_focus(&active_modal.end_focus_handle),
                    ),
            )
            .into_any_element()
    }
}

use std::{collections::HashMap, rc::Rc};

type OverlayRender = Rc<dyn Fn(&mut Window, &mut App) -> gpui::AnyElement>;
type OverlayClose = Rc<dyn Fn(&mut Window, &mut App, &'static str)>;

#[doc(hidden)]
pub struct WindowOverlay {
    pub owner: &'static str,
    /// The factory is running and its new controls have no dispatch nodes yet.
    pub pending: bool,
    pub origin: Option<FocusHandle>,
    pub focus: Vec<FocusHandle>,
    pub render: Option<OverlayRender>,
    pub close: OverlayClose,
}

struct ClosedOverlay {
    focused: FocusHandle,
    focus: Vec<FocusHandle>,
    origin: Option<FocusHandle>,
}

impl ClosedOverlay {
    fn contains(&self, focus: &FocusHandle, window: &Window) -> bool {
        &self.focused == focus
            || self
                .focus
                .iter()
                .any(|handle| handle.contains(focus, window))
    }
}

#[derive(Default)]
struct WindowOverlays {
    active: HashMap<gpui::WindowId, WindowOverlay>,
    underlay: HashMap<gpui::WindowId, WindowOverlay>,
    closed: HashMap<gpui::WindowId, ClosedOverlay>,
    roots: HashMap<gpui::WindowId, gpui::WeakFocusHandle>,
    fallback: HashMap<gpui::WindowId, gpui::WeakFocusHandle>,
}
impl gpui::Global for WindowOverlays {}

fn focused_window_overlay(
    window: &Window,
    cx: &App,
) -> Option<(Vec<FocusHandle>, Option<FocusHandle>)> {
    let overlay = cx
        .try_global::<WindowOverlays>()?
        .active
        .get(&window.window_handle().window_id())?;
    if overlay
        .focus
        .iter()
        .any(|handle| handle.contains_focused(window, cx))
    {
        Some((overlay.focus.clone(), overlay.origin.clone()))
    } else {
        None
    }
}

fn record_dangling_overlay(entry: WindowOverlay, window: &Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let dangling = window.focused(cx).filter(|focused| {
        (entry.pending && !overlay_focus_is_mounted(focused, window, cx))
            || entry
                .focus
                .iter()
                .any(|handle| handle.contains(focused, window))
    });
    let closed = &mut cx.global_mut::<WindowOverlays>().closed;
    if let Some(focused) = dangling {
        closed.insert(
            window_id,
            ClosedOverlay {
                focused,
                focus: entry.focus,
                origin: entry.origin,
            },
        );
    }
}

fn window_overlays(cx: &mut App) -> &mut WindowOverlays {
    if !cx.has_global::<WindowOverlays>() {
        cx.set_global(WindowOverlays::default());
        cx.on_window_closed(|cx, id| {
            let overlays = cx.global_mut::<WindowOverlays>();
            overlays.active.remove(&id);
            overlays.underlay.remove(&id);
            overlays.closed.remove(&id);
            overlays.roots.remove(&id);
            overlays.fallback.remove(&id);
        })
        .detach();
    }
    cx.global_mut::<WindowOverlays>()
}

#[doc(hidden)]
pub fn window_overlay_origin(window: &Window, cx: &App) -> Option<FocusHandle> {
    window_overlay_origin_for(&window.focused(cx)?, window, cx)
}

pub(crate) fn window_overlay_origin_for(
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Option<FocusHandle> {
    let window_id = window.window_handle().window_id();
    if let Some(overlays) = cx.try_global::<WindowOverlays>() {
        if let Some(active) = overlays.active.get(&window_id)
            && active
                .focus
                .iter()
                .any(|handle| handle.contains(focus, window))
        {
            return active.origin.clone();
        }
        if let Some(closed) = overlays.closed.get(&window_id)
            && closed.contains(focus, window)
        {
            return closed.origin.clone();
        }
    }
    Some(focus.clone())
}

pub(crate) fn focus_window_overlay_origin(
    origin: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let window_id = window.window_handle().window_id();
    let fallback = window_overlays(cx)
        .fallback
        .get(&window_id)
        .and_then(gpui::WeakFocusHandle::upgrade);
    for target in origin.into_iter().chain(fallback.as_ref()) {
        if overlay_focus_is_mounted(target, window, cx) {
            target.focus(window, cx);
            return;
        }
    }
    window.blur(cx);
}

pub(crate) fn has_window_overlay_root(window: &Window, cx: &App) -> bool {
    cx.try_global::<WindowOverlays>()
        .and_then(|overlays| overlays.roots.get(&window.window_handle().window_id()))
        .and_then(gpui::WeakFocusHandle::upgrade)
        .is_some()
}

fn overlay_focus_is_mounted(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    cx.try_global::<WindowOverlays>()
        .and_then(|overlays| overlays.roots.get(&window.window_handle().window_id()))
        .and_then(gpui::WeakFocusHandle::upgrade)
        .is_some_and(|root| root.contains(focus, window))
}

#[doc(hidden)]
pub fn finish_window_overlay(window: &Window, cx: &mut App, focus: &FocusHandle) -> bool {
    let Some(overlay) = window_overlays(cx)
        .active
        .get_mut(&window.window_handle().window_id())
        .filter(|overlay| overlay.pending && overlay.focus.contains(focus))
    else {
        return false;
    };
    overlay.pending = false;
    true
}

#[doc(hidden)]
pub fn set_window_overlay(window: &mut Window, cx: &mut App, overlay: WindowOverlay) {
    close_window_overlay(window, cx, "replaced");
    let window_id = window.window_handle().window_id();
    window_overlays(cx).active.insert(window_id, overlay);
    window.refresh();
}

pub(crate) fn set_window_overlay_above(
    window: &mut Window,
    cx: &mut App,
    parent: &'static str,
    overlay: WindowOverlay,
) {
    let id = window.window_handle().window_id();
    let overlays = window_overlays(cx);
    let entry = overlays
        .active
        .remove(&id)
        .filter(|entry| entry.owner == parent)
        .expect("the parent overlay must be active");
    overlays.underlay.insert(id, entry);
    overlays.active.insert(id, overlay);
    window.refresh();
}

pub(crate) fn window_overlay_contains_focus(
    owner: &'static str,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    let id = window.window_handle().window_id();
    cx.try_global::<WindowOverlays>().is_some_and(|overlays| {
        overlays
            .active
            .get(&id)
            .into_iter()
            .chain(overlays.underlay.get(&id))
            .any(|entry| {
                entry.owner == owner
                    && entry
                        .focus
                        .iter()
                        .any(|handle| handle.contains(focus, window))
            })
    })
}

pub(crate) fn window_overlay_has_child(owner: &'static str, window: &Window, cx: &App) -> bool {
    cx.try_global::<WindowOverlays>()
        .and_then(|overlays| overlays.underlay.get(&window.window_handle().window_id()))
        .is_some_and(|entry| entry.owner == owner)
}

#[doc(hidden)]
pub fn clear_window_overlay(window: &Window, cx: &mut App, owner: &'static str) {
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    let id = window.window_handle().window_id();
    let overlays = &mut cx.global_mut::<WindowOverlays>().active;
    if overlays.get(&id).is_some_and(|entry| entry.owner == owner)
        && let Some(entry) = overlays.remove(&id)
    {
        record_dangling_overlay(entry, window, cx);
    }
}

#[doc(hidden)]
pub fn close_window_overlay(window: &mut Window, cx: &mut App, reason: &'static str) {
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    let id = window.window_handle().window_id();
    let overlays = cx.global_mut::<WindowOverlays>();
    let top = overlays.active.remove(&id);
    let parent = overlays.underlay.remove(&id);
    for entry in top.into_iter().chain(parent) {
        finish_close(entry, window, cx, reason);
    }
}

pub(crate) fn close_top_window_overlay(window: &mut Window, cx: &mut App, reason: &'static str) {
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    let id = window.window_handle().window_id();
    let overlays = cx.global_mut::<WindowOverlays>();
    let Some(entry) = overlays.active.remove(&id) else {
        return;
    };
    if let Some(parent) = overlays.underlay.remove(&id) {
        overlays.active.insert(id, parent);
    }
    finish_close(entry, window, cx, reason);
}

fn finish_close(entry: WindowOverlay, window: &mut Window, cx: &mut App, reason: &'static str) {
    (entry.close)(window, cx, reason);
    record_dangling_overlay(entry, window, cx);
    window.refresh();
}

/// Renders the window overlay. The root must track focus above the window
/// content and the overlay so focus restoration can validate either subtree.
#[doc(hidden)]
pub fn render_menu_overlay(
    root: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let window_id = window.window_handle().window_id();
    window_overlays(cx)
        .roots
        .insert(window_id, root.downgrade());
    if cx
        .try_global::<WindowOverlays>()
        .is_some_and(|overlays| overlays.closed.contains_key(&window_id))
    {
        // The closing frame can still see the old dispatch tree during render.
        window.defer(cx, move |window, cx| {
            let retained = cx.global::<WindowOverlays>().closed.get(&window_id);
            let focused = window
                .focused(cx)
                .filter(|focus| retained.is_some_and(|closed| closed.contains(focus, window)));
            if focused.is_none_or(|focus| !overlay_focus_is_mounted(&focus, window, cx)) {
                cx.global_mut::<WindowOverlays>().closed.remove(&window_id);
            }
        });
    }
    let overlays = cx.global::<WindowOverlays>();
    let parent = overlays
        .underlay
        .get(&window_id)
        .and_then(|entry| entry.render.clone());
    let top = overlays
        .active
        .get(&window_id)
        .and_then(|entry| entry.render.clone());
    match (parent, top) {
        (Some(parent), Some(top)) => div()
            .absolute()
            .inset_0()
            .child(parent(window, cx))
            .child(top(window, cx))
            .into_any_element(),
        (_, Some(top)) => top(window, cx),
        _ => div().absolute().into_any_element(),
    }
}
