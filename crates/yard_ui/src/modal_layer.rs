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
            close_window_overlay(window, cx, OverlayCloseReason::Modal);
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
        overlays_mut(window, cx).fallback = Some(focus_handle.downgrade());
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
        overlays_mut(window, cx).fallback =
            self.focus_fallback.as_ref().map(FocusHandle::downgrade);
        active_modal.modal.on_hide(window, cx);
        let had_overlay = overlays(window, cx).is_some_and(|state| state.active.is_some());
        let restore = had_overlay
            || reason == ModalHideReason::ClickOutside
            || active_modal.focus_handle.contains_focused(window, cx);
        if had_overlay {
            close_window_overlay(window, cx, OverlayCloseReason::Modal);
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
            close_window_overlay(window, cx, OverlayCloseReason::FocusOut);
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
        if self.active_modal.is_none()
            && let Some(root) = &self.focus_fallback
            && overlays(window, cx)
                .and_then(|state| state.fallback.as_ref())
                .is_none()
        {
            let fallback = root.downgrade();
            window.defer(cx, move |window, cx| {
                overlays_mut(window, cx).fallback.get_or_insert(fallback);
            });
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

/// Why a window overlay was dismissed.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayCloseReason {
    Escape,
    Tab,
    Run,
    Toggle,
    Outside,
    Dismiss,
    Collapse,
    Replaced,
    Modal,
    FocusOut,
    NoRoom,
    WindowInactive,
    TriggerRemoved,
    LocaleChanged,
    ThemeListChanged,
    MenuBarSwitch,
    MenusChanged,
    Disabled,
    LayoutChanged,
    Alt,
    F10,
    Commit,
}

impl OverlayCloseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Escape => "escape",
            Self::Tab => "tab",
            Self::Run => "run",
            Self::Toggle => "toggle",
            Self::Outside => "outside",
            Self::Dismiss => "dismiss",
            Self::Collapse => "collapse",
            Self::Replaced => "replaced",
            Self::Modal => "modal",
            Self::FocusOut => "focus-out",
            Self::NoRoom => "no-room",
            Self::WindowInactive => "window-inactive",
            Self::TriggerRemoved => "trigger-removed",
            Self::LocaleChanged => "locale-changed",
            Self::ThemeListChanged => "theme-list-changed",
            Self::MenuBarSwitch => "menu-bar-switch",
            Self::MenusChanged => "menus-changed",
            Self::Disabled => "disabled",
            Self::LayoutChanged => "layout-changed",
            Self::Alt => "alt",
            Self::F10 => "f10",
            Self::Commit => "commit",
        }
    }

    pub(crate) fn restores_focus(self) -> bool {
        !matches!(self, Self::Outside | Self::FocusOut | Self::MenuBarSwitch)
    }
}

type OverlayRender = Rc<dyn Fn(&mut Window, &mut App) -> gpui::AnyElement>;
type OverlayClose = Rc<dyn Fn(&mut Window, &mut App, OverlayCloseReason)>;

#[doc(hidden)]
pub struct WindowOverlay {
    pub owner: &'static str,
    /// The factory is running and its new controls have no dispatch nodes yet.
    pub pending: bool,
    pub origin: Option<FocusHandle>,
    pub focus: Vec<FocusHandle>,
    pub render: Option<OverlayFrame>,
    pub close: OverlayClose,
}

#[doc(hidden)]
pub struct OverlayFrame {
    /// Bar popups are drawn with the window bars.
    pub draw: Option<OverlayRender>,
    pub on_loss: fn(OverlayCloseReason, &mut Window, &mut App),
}

fn check_underlay(underlay: Option<FocusHandle>, window: &mut Window, cx: &mut App) -> bool {
    let Some(surface) = underlay else {
        return false;
    };
    let Some(on_loss) = overlays(window, cx)
        .and_then(|state| state.underlay.as_ref())
        .filter(|entry| entry.focus.first() == Some(&surface))
        .and_then(|entry| Some(entry.render.as_ref()?.on_loss))
    else {
        return false;
    };
    if !surface.is_rendered(window) {
        on_loss(OverlayCloseReason::NoRoom, window, cx);
        return true;
    }
    false
}

fn check_overlay(surface: FocusHandle, window: &mut Window, cx: &mut App) {
    let Some(entry) = overlays(window, cx)
        .and_then(|state| state.active.as_ref())
        .filter(|entry| entry.focus.first() == Some(&surface))
    else {
        return;
    };
    let Some(frame) = &entry.render else {
        return;
    };
    if !surface.is_rendered(window) {
        (frame.on_loss)(OverlayCloseReason::NoRoom, window, cx);
    } else if !entry
        .focus
        .iter()
        .any(|handle| handle.is_rendered(window) && handle.contains_focused(window, cx))
    {
        (frame.on_loss)(OverlayCloseReason::FocusOut, window, cx);
    }
}

/// A close must leave a focus move to a different, visible control intact.
#[doc(hidden)]
pub fn may_restore_overlay_focus<'a>(
    handles: impl IntoIterator<Item = &'a FocusHandle>,
    window: &Window,
    cx: &App,
) -> bool {
    window.focused(cx).is_none_or(|focus| {
        !focus.is_rendered(window)
            || handles
                .into_iter()
                .any(|handle| handle.contains(&focus, window))
    })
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
struct WindowOverlays(HashMap<gpui::WindowId, OverlayState>);
impl gpui::Global for WindowOverlays {}

#[derive(Default)]
struct OverlayState {
    active: Option<WindowOverlay>,
    underlay: Option<WindowOverlay>,
    menu: Option<Entity<crate::menu::OpenMenu>>,
    closed: Option<ClosedOverlay>,
    root: Option<gpui::WeakFocusHandle>,
    fallback: Option<gpui::WeakFocusHandle>,
}

fn overlays<'a>(window: &Window, cx: &'a App) -> Option<&'a OverlayState> {
    cx.try_global::<WindowOverlays>()?
        .0
        .get(&window.window_handle().window_id())
}

fn focused_window_overlay(
    window: &Window,
    cx: &App,
) -> Option<(Vec<FocusHandle>, Option<FocusHandle>)> {
    let overlay = overlays(window, cx)?.active.as_ref()?;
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
    let dangling = window.focused(cx).filter(|focused| {
        (entry.pending && !focused.is_rendered(window))
            || entry
                .focus
                .iter()
                .any(|handle| handle.contains(focused, window))
    });
    if let Some(focused) = dangling {
        overlays_mut(window, cx).closed = Some(ClosedOverlay {
            focused,
            focus: entry.focus,
            origin: entry.origin,
        });
    }
}

fn overlays_mut<'a>(window: &Window, cx: &'a mut App) -> &'a mut OverlayState {
    if !cx.has_global::<WindowOverlays>() {
        cx.set_global(WindowOverlays::default());
        cx.on_window_closed(|cx, id| {
            cx.global_mut::<WindowOverlays>().0.remove(&id);
        })
        .detach();
    }
    cx.global_mut::<WindowOverlays>()
        .0
        .entry(window.window_handle().window_id())
        .or_default()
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
    if let Some(state) = overlays(window, cx) {
        if let Some(active) = &state.active
            && active
                .focus
                .iter()
                .any(|handle| handle.contains(focus, window))
        {
            return active.origin.clone();
        }
        if let Some(closed) = &state.closed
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
    let fallback = overlays(window, cx)
        .and_then(|state| state.fallback.as_ref())
        .and_then(gpui::WeakFocusHandle::upgrade);
    for target in origin.into_iter().chain(fallback.as_ref()) {
        if target.is_rendered(window) {
            target.focus(window, cx);
            return;
        }
    }
    window.blur(cx);
}

pub(crate) fn window_overlay_root(window: &Window, cx: &App) -> Option<FocusHandle> {
    overlays(window, cx)
        .and_then(|state| state.root.as_ref())
        .and_then(gpui::WeakFocusHandle::upgrade)
}

#[doc(hidden)]
pub fn finish_window_overlay(
    window: &Window,
    cx: &mut App,
    focus: &FocusHandle,
    draw: OverlayRender,
    close: OverlayClose,
) -> bool {
    let Some(overlay) = overlays_mut(window, cx)
        .active
        .as_mut()
        .filter(|overlay| overlay.pending && overlay.focus.contains(focus))
    else {
        return false;
    };
    overlay.pending = false;
    if let Some(frame) = overlay.render.as_mut() {
        frame.draw = Some(draw);
    }
    overlay.close = close;
    true
}

#[doc(hidden)]
pub fn set_window_overlay(window: &mut Window, cx: &mut App, overlay: WindowOverlay) {
    close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    overlays_mut(window, cx).active = Some(overlay);
    window.refresh();
}

pub(crate) fn window_overlay_contains_focus(
    owner: &'static str,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    overlays(window, cx).is_some_and(|state| {
        state.active.iter().chain(&state.underlay).any(|entry| {
            entry.owner == owner
                && entry
                    .focus
                    .iter()
                    .any(|handle| handle.contains(focus, window))
        })
    })
}

pub(crate) fn window_overlay_has_child(owner: &'static str, window: &Window, cx: &App) -> bool {
    overlays(window, cx)
        .and_then(|state| state.underlay.as_ref())
        .is_some_and(|entry| entry.owner == owner)
}

pub(crate) fn set_menu_overlay(
    window: &mut Window,
    cx: &mut App,
    overlay: WindowOverlay,
    menu: Entity<crate::menu::OpenMenu>,
    above: Option<&'static str>,
) {
    if above.is_none() {
        close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    }
    let state = overlays_mut(window, cx);
    if let Some(parent) = above {
        state.underlay = Some(
            state
                .active
                .replace(overlay)
                .filter(|entry| entry.owner == parent)
                .expect("the parent overlay must be active"),
        );
    } else {
        state.active = Some(overlay);
    }
    state.menu = Some(menu);
    window.refresh();
}

pub(crate) fn active_menu(window: &Window, cx: &App) -> Option<Entity<crate::menu::OpenMenu>> {
    overlays(window, cx)?.menu.clone()
}

pub(crate) fn set_menu_overlay_focus(window: &Window, cx: &mut App, focus: Vec<FocusHandle>) {
    if let Some(entry) = overlays_mut(window, cx)
        .active
        .as_mut()
        .filter(|entry| entry.owner == "menu")
    {
        entry.focus = focus;
    }
}

#[doc(hidden)]
pub fn clear_window_overlay(window: &Window, cx: &mut App, owner: &'static str) {
    if overlays(window, cx)
        .and_then(|state| state.active.as_ref())
        .is_some_and(|entry| entry.owner == owner)
    {
        let state = overlays_mut(window, cx);
        if let Some(entry) = state.active.take() {
            if entry.owner == "menu" {
                state.menu = None;
            }
            record_dangling_overlay(entry, window, cx);
        }
    }
}

#[doc(hidden)]
pub fn close_window_overlay(window: &mut Window, cx: &mut App, reason: OverlayCloseReason) {
    if overlays(window, cx).is_none() {
        return;
    }
    let state = overlays_mut(window, cx);
    let active = state.active.take();
    let underlay = state.underlay.take();
    // When a menu and the popup under it close together, keep the popup's origin.
    let origin = underlay
        .as_ref()
        .or(active.as_ref())
        .and_then(|entry| entry.origin.clone());
    for mut entry in active.into_iter().chain(underlay) {
        entry.origin = origin.clone();
        finish_close(entry, window, cx, reason);
    }
}

pub(crate) fn close_top_window_overlay(
    window: &mut Window,
    cx: &mut App,
    reason: OverlayCloseReason,
) {
    if overlays(window, cx).is_none() {
        return;
    }
    let state = overlays_mut(window, cx);
    let Some(entry) = state.active.take() else {
        return;
    };
    state.active = state.underlay.take();
    finish_close(entry, window, cx, reason);
}

fn finish_close(
    entry: WindowOverlay,
    window: &mut Window,
    cx: &mut App,
    reason: OverlayCloseReason,
) {
    let menu = if entry.owner == "menu" {
        overlays_mut(window, cx).menu.take()
    } else {
        None
    };
    (entry.close)(window, cx, reason);
    if let Some(menu) = menu {
        menu.update(cx, |menu, _| menu.cancel_pending());
    }
    record_dangling_overlay(entry, window, cx);
    window.refresh();
}

// The closing frame can still see the old dispatch tree during render.
fn prune_closed_overlay(window: &mut Window, cx: &mut App) {
    let retained = overlays(window, cx).and_then(|state| state.closed.as_ref());
    let focused = window
        .focused(cx)
        .filter(|focus| retained.is_some_and(|closed| closed.contains(focus, window)));
    if focused.is_none_or(|focus| !focus.is_rendered(window)) {
        overlays_mut(window, cx).closed = None;
    }
}

/// Identifies a window with a dedicated overlay host so controls need no local host.
#[doc(hidden)]
pub fn render_menu_overlay(
    root: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    if window_overlay_root(window, cx).as_ref() != Some(root) {
        let root = root.downgrade();
        window.defer(cx, move |window, cx| {
            overlays_mut(window, cx).root = Some(root)
        });
    }
    render_window_overlay(window, cx)
}

pub(crate) fn render_window_overlay(window: &mut Window, cx: &mut App) -> gpui::AnyElement {
    let Some(state) = overlays(window, cx) else {
        return div().absolute().into_any_element();
    };
    let draw = |entry: &WindowOverlay| entry.render.as_ref()?.draw.clone();
    let parent = state.underlay.as_ref().and_then(draw);
    let top = state.active.as_ref().and_then(draw);
    let closed = state.closed.is_some();
    if let Some(surface) = state
        .active
        .as_ref()
        .and_then(|entry| entry.focus.first())
        .cloned()
    {
        let underlay = state
            .underlay
            .as_ref()
            .and_then(|entry| entry.focus.first())
            .cloned();
        // GPUI can draw before dispatching a key that opens a submenu. A focus
        // move since that draw belongs to the next frame.
        let focused = window.focused(cx);
        window.defer(cx, move |window, cx| {
            if check_underlay(underlay, window, cx) {
                return;
            }
            if window.focused(cx) == focused {
                check_overlay(surface, window, cx);
            } else {
                window.refresh();
            }
        });
    }
    if closed {
        window.defer(cx, prune_closed_overlay);
    }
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
