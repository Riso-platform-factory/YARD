//! Adapts Zed's `crates/workspace/src/toast_layer.rs` and
//! `crates/notifications/src/status_toast.rs` at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{
    Icon, IconButton, IconButtonShape, IconName, IconSize, Space, TextColor, Tooltip, raised_frame,
};
use gpui::{
    AnimationExt, AnyWindowHandle, App, Context, DispatchPhase, ElementId, FocusHandle, Hitbox,
    HitboxBehavior, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseExitEvent,
    MouseMoveEvent, ParentElement, Pixels, Point, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, WeakFocusHandle, Window,
    accesskit::Live, canvas, div,
};
use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
use ui::{animation::AnimationDuration, prelude::*};

const MINIMUM_RESUME_DURATION: Duration = Duration::from_millis(800);
const MAX_WAITING_TOASTS: usize = 20;

type LocalizedText = Box<dyn Fn(&App) -> SharedString>;
type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The severity of a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Warning,
    Error,
}
impl ToastKind {
    fn duration(self) -> Duration {
        match self {
            Self::Info | Self::Warning => Duration::from_secs(10),
            Self::Error => Duration::from_secs(30),
        }
    }

    fn a11y_role(self) -> Role {
        match self {
            Self::Info => Role::Status,
            Self::Warning | Self::Error => Role::Alert,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
    fn icon(self) -> (IconName, TextColor) {
        match self {
            Self::Info => (IconName::Info, TextColor::Muted),
            Self::Warning => (IconName::Warning, TextColor::Warning),
            Self::Error => (IconName::XCircle, TextColor::Error),
        }
    }
}

/// What a toast shows.
pub struct Toast {
    owner: Option<SharedString>,
    key: Option<SharedString>,
    kind: ToastKind,
    text: LocalizedText,
    action: Option<(LocalizedText, Handler)>,
}
impl Toast {
    pub fn new(kind: ToastKind, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self::localized(kind, move |_| text.clone())
    }

    /// Creates a toast whose message is resolved whenever the toast is drawn.
    pub fn localized(kind: ToastKind, text: impl Fn(&App) -> SharedString + 'static) -> Self {
        Self {
            owner: None,
            key: None,
            kind,
            text: Box::new(text),
            action: None,
        }
    }

    /// Scopes replacement and dismissal to an extension.
    pub fn owner(mut self, name: impl Into<SharedString>) -> Self {
        self.owner = Some(name.into());
        self
    }

    /// Replaces a visible or waiting toast with the same owner and key in this window.
    pub fn key(mut self, id: impl Into<SharedString>) -> Self {
        self.key = Some(id.into());
        self
    }

    fn matches(&self, owner: Option<&str>, key: Option<&str>) -> bool {
        self.owner.as_deref() == owner && key.is_none_or(|key| self.key.as_deref() == Some(key))
    }

    /// Sets the toast's one button, replacing any previous button.
    pub fn action(
        self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let label = label.into();
        self.localized_action(move |_| label.clone(), on_click)
    }

    /// Sets a button whose label is resolved whenever the toast is drawn.
    pub fn localized_action(
        mut self,
        label: impl Fn(&App) -> SharedString + 'static,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((Box::new(label), Rc::new(on_click)));
        self
    }
}

/// Why a toast was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastHideReason {
    Timeout,
    DismissButton,
    Action,
    MiddleClick,
    HideToast,
    Replaced,
}
impl ToastHideReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::DismissButton => "dismiss-button",
            Self::Action => "action",
            Self::MiddleClick => "middle-click",
            Self::HideToast => "hide-toast",
            Self::Replaced => "replaced",
        }
    }
}
struct DismissTimer {
    instant_started: Instant,
    _task: Task<()>,
}

#[derive(Clone)]
struct ToastControls {
    action: Option<FocusHandle>,
    copy: Option<FocusHandle>,
    dismiss: FocusHandle,
}

impl ToastControls {
    fn has_focus(&self, window: &Window) -> bool {
        self.dismiss.is_focused(window)
            || self
                .copy
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window))
            || self
                .action
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window))
    }
}

struct VisibleToast {
    toast: Toast,
    controls: ToastControls,
    action_running: bool,
    painted: bool,
    announcement_pending: Rc<Cell<bool>>,
}

enum ToastPointer {
    Untracked,
    Outside,
    At(Point<Pixels>),
}

/// A window's transient message layer.
pub struct ToastLayer {
    active_toast: Option<VisibleToast>,
    waiting: VecDeque<Toast>,
    id: usize,
    entrance_snapped: bool,
    duration_remaining: Duration,
    dismiss_timer: Option<DismissTimer>,
    hovered: bool,
    pointer: ToastPointer,
    focused: bool,
    inactive: bool,
    window: Option<AnyWindowHandle>,
    focus_scope: Option<FocusHandle>,
    previous_focus: Option<WeakFocusHandle>,
    _window_subscriptions: Vec<Subscription>,
}

impl Default for ToastLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastLayer {
    pub fn new() -> Self {
        Self {
            active_toast: None,
            waiting: VecDeque::new(),
            id: 0,
            entrance_snapped: false,
            duration_remaining: Duration::ZERO,
            dismiss_timer: None,
            hovered: false,
            pointer: ToastPointer::Untracked,
            focused: false,
            inactive: false,
            window: None,
            focus_scope: None,
            previous_focus: None,
            _window_subscriptions: Vec::new(),
        }
    }

    /// Creates a layer that follows the window's activation and focus.
    pub fn for_window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut layer = Self::new();
        layer.attach_to_window(window, cx);
        layer
    }

    fn attach_to_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_scope = cx.focus_handle();
        self._window_subscriptions = vec![
            cx.observe_window_activation(window, |this, window, cx| {
                this.inactive = !window.is_window_active();
                this.sync_timer("inactive", cx);
            }),
            cx.on_focus_in(&focus_scope, window, |this, window, cx| {
                this.sync_focus(window, cx);
            }),
            cx.on_focus_out(&focus_scope, window, |this, _, window, cx| {
                this.sync_focus(window, cx);
            }),
        ];
        self.window = Some(window.window_handle());
        self.focus_scope = Some(focus_scope);
        self.inactive = !window.is_window_active();
        self.sync_timer("inactive", cx);
    }

    pub fn show_toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        if toast.key.is_some() {
            let same_key =
                |other: &Toast| other.matches(toast.owner.as_deref(), toast.key.as_deref());
            if self
                .active_toast
                .as_ref()
                .is_some_and(|active| same_key(&active.toast))
            {
                self.remove_active(ToastHideReason::Replaced.as_str(), cx);
                self.promote(toast, cx);
                return;
            }
            if let Some(waiting) = self.waiting.iter_mut().find(|t| same_key(t)) {
                *waiting = toast;
                return;
            }
        }
        if self.has_active_toast() {
            let waiting = (self.waiting.len() + 1).min(MAX_WAITING_TOASTS);
            let _group =
                tracing::info_span!("toast-enqueue", kind = toast.kind.as_str(), waiting).entered();
            if self.waiting.len() == MAX_WAITING_TOASTS {
                let index = match self.waiting.iter().position(|t| t.kind != ToastKind::Error) {
                    Some(index) => index,
                    None if toast.kind == ToastKind::Error => 0,
                    None => {
                        tracing::info!(
                            kind = toast.kind.as_str(),
                            "refused toast while only errors wait"
                        );
                        return;
                    }
                };
                let dropped = self.waiting.remove(index).unwrap();
                tracing::info!(kind = dropped.kind.as_str(), "dropped oldest waiting toast");
            }
            self.waiting.push_back(toast);
            cx.notify();
            return;
        }
        self.promote(toast, cx);
    }

    fn promote(&mut self, toast: Toast, cx: &mut Context<Self>) {
        self.id += 1;
        self.entrance_snapped = false;
        self.duration_remaining = toast.kind.duration();
        self.active_toast = Some(VisibleToast {
            controls: ToastControls {
                action: toast
                    .action
                    .as_ref()
                    .map(|_| cx.focus_handle().tab_stop(true)),
                copy: (toast.kind == ToastKind::Error).then(|| cx.focus_handle()),
                dismiss: cx.focus_handle(),
            },
            toast,
            action_running: false,
            painted: false,
            announcement_pending: Rc::new(Cell::new(true)),
        });
        cx.notify();
    }

    pub fn hide_toast(&mut self, reason: ToastHideReason, cx: &mut Context<Self>) {
        self.dismiss(self.id, reason.as_str(), cx);
    }

    /// Removes the owner's keyed toast, or only its visible toast when no key is given.
    pub fn hide_owned(&mut self, owner: &str, key: Option<&str>, cx: &mut Context<Self>) {
        self.hide_matching(Some(owner), key, cx);
    }

    /// Removes an unowned toast with this key, whether visible or waiting.
    pub fn hide_key(&mut self, id: &str, cx: &mut Context<Self>) {
        self.hide_matching(None, Some(id), cx);
    }

    fn hide_matching(&mut self, owner: Option<&str>, key: Option<&str>, cx: &mut Context<Self>) {
        if self
            .active_toast
            .as_ref()
            .is_some_and(|active| active.toast.matches(owner, key))
        {
            self.hide_toast(ToastHideReason::HideToast, cx);
        } else if key.is_some()
            && let Some(index) = self.waiting.iter().position(|t| t.matches(owner, key))
        {
            self.waiting.remove(index);
            cx.notify();
        }
    }

    fn dismiss(&mut self, id: usize, reason: &'static str, cx: &mut Context<Self>) {
        if !self.is_current(id) {
            return;
        }
        self.remove_active(reason, cx);
        let index = self
            .waiting
            .iter()
            .position(|t| t.kind == ToastKind::Error)
            .unwrap_or(0);
        if let Some(next) = self.waiting.remove(index) {
            self.promote(next, cx);
        } else {
            self.pointer = ToastPointer::Untracked;
            cx.notify();
        }
    }

    fn remove_active(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        let kind = self.active_toast.as_ref().unwrap().toast.kind;
        let _group = tracing::info_span!("toast-hide", kind = kind.as_str(), reason).entered();
        let active = self.active_toast.take().unwrap();
        self.dismiss_timer.take();
        self.hovered = false;
        self.focused = false;
        if let Some(window) = self.window {
            let controls = active.controls;
            let previous_focus = self.previous_focus.clone();
            cx.defer(move |cx| {
                // The window can close before focus is restored.
                window
                    .update(cx, |_, window, cx| {
                        if controls.has_focus(window) {
                            if let Some(focus) = previous_focus.and_then(|focus| focus.upgrade()) {
                                focus.focus(window, cx);
                            } else {
                                window.blur(cx);
                            }
                        }
                    })
                    .ok();
            });
        }
    }

    /// Returns the number of queued toasts, excluding the visible one.
    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    pub fn has_active_toast(&self) -> bool {
        self.active_toast.is_some()
    }

    fn is_current(&self, id: usize) -> bool {
        self.id == id && self.has_active_toast()
    }

    /// Moves focus to the visible toast's action or dismiss button.
    pub fn focus_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_focus(window, cx);
        if let Some(active) = &self.active_toast {
            let controls = &active.controls;
            controls
                .action
                .as_ref()
                .unwrap_or(&controls.dismiss)
                .focus(window, cx);
            self.sync_focus(window, cx);
        }
    }

    fn sync_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.focused = self
            .active_toast
            .as_ref()
            .is_some_and(|active| active.controls.has_focus(window));
        if !self.focused {
            self.previous_focus = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.sync_timer("focus", cx);
    }

    fn after_paint(&mut self, id: usize, hitbox: &Hitbox, window: &Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_toast.as_mut().filter(|_| self.id == id) else {
            return;
        };
        if !active.painted && !matches!(self.pointer, ToastPointer::Outside) {
            self.pointer = ToastPointer::At(window.mouse_position());
        }
        self.hovered = match self.pointer {
            ToastPointer::At(position) => hitbox.is_hovered_at(position, window),
            ToastPointer::Untracked | ToastPointer::Outside => false,
        };
        if active.painted {
            self.sync_timer("hover", cx);
            return;
        }

        active.painted = true;
        let _group = tracing::info_span!("toast-show", kind = active.toast.kind.as_str()).entered();
        self.inactive = !window.is_window_active();
        self.focused = active.controls.has_focus(window);
        if !self.is_paused() {
            self.start_dismiss_timer(self.duration_remaining, cx);
            tracing::debug!(
                duration_ms = self.duration_remaining.as_millis() as u64,
                "timer started"
            );
        }
    }

    fn is_paused(&self) -> bool {
        self.hovered || self.focused || self.inactive
    }

    fn sync_timer(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        if !self
            .active_toast
            .as_ref()
            .is_some_and(|active| active.painted)
        {
            return;
        }
        if self.is_paused() {
            self.pause_dismiss_timer(reason, cx);
        } else {
            self.restart_dismiss_timer(reason, cx);
        }
    }

    fn start_dismiss_timer(&mut self, duration: Duration, cx: &mut Context<Self>) {
        let instant_started = cx.background_executor().now();
        let id = self.id;
        let deadline = cx.background_executor().timer(duration);
        let task = cx.spawn(async move |this, cx| {
            deadline.await;
            // Fails only when the view or window has gone.
            this.update(cx, |this, cx| {
                this.dismiss(id, ToastHideReason::Timeout.as_str(), cx);
            })
            .ok();
        });
        self.duration_remaining = duration;
        self.dismiss_timer = Some(DismissTimer {
            instant_started,
            _task: task,
        });
    }
    fn pause_dismiss_timer(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        let Some(timer) = self.dismiss_timer.take() else {
            return;
        };
        self.duration_remaining = self.duration_remaining.saturating_sub(
            cx.background_executor()
                .now()
                .duration_since(timer.instant_started),
        );
        tracing::debug!(
            remaining_ms = u64::try_from(self.duration_remaining.as_millis()).unwrap_or(u64::MAX),
            reason,
            "timer paused"
        );
    }
    fn restart_dismiss_timer(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        if self.dismiss_timer.is_some() {
            return;
        }
        let duration = self.duration_remaining.max(MINIMUM_RESUME_DURATION);
        self.start_dismiss_timer(duration, cx);
        tracing::debug!(
            remaining_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
            reason,
            "timer resumed"
        );
    }
}
fn invoke_action(layer: &WeakEntity<ToastLayer>, id: usize, window: &mut Window, cx: &mut App) {
    let action = layer
        .update(cx, |this, _| {
            let active = this
                .active_toast
                .as_mut()
                .filter(|active| this.id == id && !active.action_running)?;
            let (_, handler) = active.toast.action.as_ref()?;
            active.action_running = true;
            Some((active.toast.kind, handler.clone()))
        })
        .ok()
        .flatten();
    if let Some((kind, handler)) = action {
        tracing::info_span!("toast-action", kind = kind.as_str()).in_scope(|| handler(window, cx));
        // Fails only when the view or window has gone.
        layer
            .update(cx, |this, cx| {
                this.dismiss(id, ToastHideReason::Action.as_str(), cx);
            })
            .ok();
    }
}

impl Render for ToastLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window.is_none() {
            self.attach_to_window(window, cx);
        }
        self.sync_focus(window, cx);
        let Some(active) = &self.active_toast else {
            return div().into_any_element();
        };
        let VisibleToast {
            toast,
            controls,
            announcement_pending,
            ..
        } = active;
        let kind = toast.kind;
        tracing::trace!(kind = kind.as_str(), "rendering toast layer");
        let (icon, color) = kind.icon();
        let id = self.id;
        let text = (toast.text)(cx);
        let announcement_pending = announcement_pending.clone();
        let announcement = toast_announcement(kind, &text);
        let viewport = window.viewport_size();
        let margin = gpui::px(16.); // ui-rules: minimum window edge clearance for the toast
        let width = (viewport.width - margin * 2.).clamp(Pixels::ZERO, window.rem_size() * 30.);
        let message = h_flex()
            .id("toast-message")
            .min_w_0()
            .max_w_full()
            .role(kind.a11y_role())
            .aria_label(text.clone())
            .aria_value(text.clone())
            .gap_2()
            .child(Icon::new(icon).size(IconSize::Small).color(color))
            .child(
                div()
                    .id("toast-text")
                    .debug_selector(|| "TOAST-MESSAGE".into())
                    .min_w_0()
                    .max_h(viewport.height * 0.4)
                    .overflow_y_scroll()
                    .child(Label::new(text.clone()).color(Color::Default)),
            );
        let message =
            crate::a11y_producer::produce(message.into_element(), move |_, node, window, _| {
                let mut prepared = announcement.clone();
                if !announcement_pending.replace(false) {
                    prepared.set_live(Live::Off);
                } else {
                    window.request_animation_frame();
                }
                if let Some(bounds) = node.bounds() {
                    prepared.set_bounds(bounds);
                }
                *node = prepared;
                Vec::new()
            });
        let row = raised_frame(h_flex(), cx)
            .id("toast")
            .debug_selector(|| "TOAST".into())
            .max_w(width)
            .flex_wrap()
            .gap_2()
            .py_1p5()
            .pl_2p5()
            .pr_1p5()
            .flex_none()
            .child(message);
        let mut buttons = h_flex().gap_2().min_w_0().max_w_full();
        if let Some(((label, _), focus)) = toast.action.as_ref().zip(controls.action.as_ref()) {
            let layer = cx.weak_entity();
            let action = crate::Button::new("toast-action", label(cx))
                .truncate(true)
                .with_focus_handle(focus.clone())
                .on_click(move |window, cx| invoke_action(&layer, id, window, cx));
            buttons = buttons.child(
                div()
                    .debug_selector(|| "TOAST-ACTION".into())
                    .flex()
                    .min_w_0()
                    .child(action),
            );
        }
        if let Some(focus) = &controls.copy {
            buttons = buttons.child(
                div()
                    .flex_none()
                    .debug_selector(|| "TOAST-COPY".into())
                    .child(crate::feedback::copy_message_button(
                        ("toast-copy", id).into(),
                        text,
                        focus.clone(),
                        window,
                        cx,
                    )),
            );
        }
        let layer = cx.weak_entity();
        let dismiss_tooltip = yard_i18n::t(cx, "yard_ui.toast_dismiss");
        buttons = buttons.child(
            div()
                .flex_none()
                .debug_selector(|| "TOAST-DISMISS".into())
                .child(
                    IconButton::new("toast-dismiss", IconName::Close)
                        .aria_label(yard_i18n::t(cx, "yard_ui.dismiss"))
                        .tooltip(Tooltip::text(dismiss_tooltip))
                        .with_focus_handle(controls.dismiss.clone())
                        .shape(IconButtonShape::Square)
                        .icon_size(IconSize::Small)
                        .icon_color(TextColor::Muted)
                        .on_click(move |_, cx| {
                            // Fails only when the view or window has gone.
                            layer
                                .update(cx, |this, cx| {
                                    this.dismiss(id, ToastHideReason::DismissButton.as_str(), cx);
                                })
                                .ok();
                        }),
                ),
        );
        let layer = cx.weak_entity();
        let pointer_hitbox = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, cx| {
                let layer_after_paint = layer.clone();
                let painted_hitbox = hitbox.clone();
                // Hit testing uses the completed frame, including overlays above the toast.
                window.defer(cx, move |window, cx| {
                    // Fails only when the view or window has gone.
                    layer_after_paint
                        .update(cx, |this, cx| {
                            this.after_paint(id, &painted_hitbox, window, cx);
                        })
                        .ok();
                });

                let layer_on_move = layer.clone();
                // Track containment during a press, when Div::on_hover reports false.
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let hovered = hitbox.is_hovered_at(event.position, window);
                        // Fails only when the view or window has gone.
                        layer_on_move
                            .update(cx, |this, cx| {
                                if this.is_current(id) {
                                    this.pointer = ToastPointer::At(event.position);
                                    this.hovered = hovered;
                                    this.sync_timer("hover", cx);
                                }
                            })
                            .ok();
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        // Fails only when the view or window has gone.
                        layer
                            .update(cx, |this, cx| {
                                if this.is_current(id) {
                                    this.pointer = ToastPointer::Outside;
                                    this.hovered = false;
                                    this.sync_timer("hover", cx);
                                }
                            })
                            .ok();
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let container_id = ElementId::from(("toast-layer-container", id));
        let container = v_flex()
            .id(container_id.clone())
            .absolute()
            .w_full()
            .bottom(Pixels::ZERO)
            .items_center()
            .child(
                h_flex()
                    .id("active-toast-container")
                    .occlude()
                    .when_some(self.focus_scope.as_ref(), |element, focus| {
                        element.track_focus(focus)
                    })
                    // Keep mouse presses on the transient surface from moving focus.
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_key_down({
                        let layer = cx.weak_entity();
                        let controls = controls.clone();
                        move |event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.modified()
                                || event.is_held
                                || !controls.has_focus(window)
                            {
                                return;
                            }
                            // Read focus at dispatch time so Tab followed by Enter
                            // can activate the new control before a redraw.
                            let reason = match event.keystroke.key.as_str() {
                                "escape" => "escape",
                                "enter" | "space" if controls.dismiss.is_focused(window) => {
                                    ToastHideReason::DismissButton.as_str()
                                }
                                "enter" | "space"
                                    if controls
                                        .action
                                        .as_ref()
                                        .is_some_and(|focus| focus.is_focused(window)) =>
                                {
                                    cx.stop_propagation();
                                    invoke_action(&layer, id, window, cx);
                                    return;
                                }
                                _ => return,
                            };
                            cx.stop_propagation();
                            // Fails only when the view or window has gone.
                            layer
                                .update(cx, |this, cx| this.dismiss(id, reason, cx))
                                .ok();
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| {
                            this.dismiss(id, ToastHideReason::MiddleClick.as_str(), cx);
                        }),
                    )
                    .child(pointer_hitbox)
                    .child(row.child(buttons)),
            );
        self.entrance_snapped |= crate::reduced_motion(cx);
        let offset = Space::S40.rems(cx).to_pixels(window.rem_size());
        let entrance_id = ElementId::from((container_id, "animate_from_bottom"));
        let entrance = if self.entrance_snapped {
            // Keep the animation wrapper ID so the live region keeps its identity.
            div()
                .id(entrance_id)
                .absolute()
                .inset_0()
                .child(container.bottom(offset))
                .into_any_element()
        } else {
            container
                .with_animation(
                    entrance_id,
                    gpui::Animation::new(AnimationDuration::Fast.into())
                        .with_easing(gpui::ease_out_quint()),
                    move |element, progress| {
                        element
                            .bottom(offset * progress)
                            .opacity(0.4 + 0.6 * progress)
                    },
                )
                .into_any_element()
        };
        div()
            .absolute()
            .size_full()
            .bottom_0()
            .left_0()
            .child(entrance)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;

fn toast_announcement(kind: ToastKind, text: &str) -> gpui::accesskit::Node {
    let mut node = gpui::accesskit::Node::new(kind.a11y_role());
    node.set_label(text.to_string());
    node.set_value(text.to_string());
    node.set_live(match kind {
        ToastKind::Info => Live::Polite,
        _ => Live::Assertive,
    });
    node
}
