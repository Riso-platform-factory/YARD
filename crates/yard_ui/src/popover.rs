use super::menu::{
    TriggerAnchor, WindowPlacement, menu_contains_point, surface_min_width, update_trigger_anchor,
    use_trigger_anchor,
};
use crate::{
    Button, OverlayCloseReason, OverlayFrame, Space, WindowOverlay, close_window_overlay,
    focus_window_overlay_origin, may_restore_overlay_focus, raised_frame, set_window_overlay,
    theming::MenuEscape,
};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ManagedView, ParentElement,
    Pixels, Point, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    WeakEntity, Window, WindowId,
    accesskit::{HasPopup, Node, Role},
    deferred, div, point,
    prelude::FluentBuilder,
};
use std::{collections::HashMap, rc::Rc};

type BuildView = Rc<dyn Fn(&mut Window, &mut App) -> Content>;

struct Content {
    view: gpui::AnyView,
    focus: gpui::FocusHandle,
    dismiss: gpui::Subscription,
}

/// A control that can be used as a popover trigger.
pub trait PopoverTrigger: IntoElement + Sized + 'static {
    fn popover_label(&self) -> SharedString;
    /// Whether the trigger can open the popover on mount. Disabled controls override this.
    fn popover_enabled(&self) -> bool {
        true
    }

    /// Returns the focus handle tracked by the rendered control.
    fn popover_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle;
    /// Renders the control with dialog popup metadata and its normal activation behavior.
    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement;
}

impl PopoverTrigger for Button {
    fn popover_label(&self) -> SharedString {
        self.label()
    }

    fn popover_enabled(&self) -> bool {
        !self.is_disabled()
    }

    fn popover_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        self.control_focus(window, cx)
    }

    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        self.on_click(open)
            .render_control(window, cx, move |button, window, cx| {
                PopupTrigger::new(
                    button
                        .aria_expanded(expanded)
                        .render(window, cx)
                        .into_element(),
                    HasPopup::Dialog,
                )
                .into_any_element()
            })
    }
}

// Add popup metadata to the same element that handles focus and activation.
pub(super) struct PopupTrigger<E: Element> {
    element: E,
    popup: HasPopup,
}

impl<E: Element> PopupTrigger<E> {
    pub(super) fn new(element: E, popup: HasPopup) -> Self {
        Self { element, popup }
    }
}

impl<E: Element> Element for PopupTrigger<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut Node) {
        self.element.write_a11y_info(node);
        node.set_has_popup(self.popup);
    }
}

/// A trigger and its anchored, dismissible view.
#[derive(IntoElement)]
pub struct Popover<T: PopoverTrigger = Button> {
    id: ElementId,
    trigger: T,
    build: BuildView,
    initially_open: bool,
    scroll_body_min_height: Option<Pixels>,
}

#[derive(Default)]
struct Triggers(HashMap<WindowId, OpenTrigger>);

struct OpenTrigger {
    focus: FocusHandle,
    id: ElementId,
    surface: ScrollHandle,
    anchor: WeakEntity<TriggerAnchor>,
}

impl gpui::Global for Triggers {}

pub(super) fn popover_contains_point(position: Point<Pixels>, window: &Window, cx: &App) -> bool {
    cx.try_global::<Triggers>()
        .and_then(|triggers| triggers.0.get(&window.window_handle().window_id()))
        .is_some_and(|trigger| trigger.surface.bounds().contains(&position))
}

impl<T: PopoverTrigger> Popover<T> {
    pub fn new<V: ManagedView>(
        id: impl Into<ElementId>,
        trigger: T,
        build: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            trigger,
            initially_open: false,
            scroll_body_min_height: None,
            build: Rc::new(move |window, cx| {
                let entity = build(window, cx);
                let focus = entity.read(cx).focus_handle(cx);
                let dismiss =
                    window.subscribe(&entity, cx, |_, _: &gpui::DismissEvent, window, cx| {
                        close_window_overlay(window, cx, OverlayCloseReason::Dismiss);
                    });
                Content {
                    view: entity.into(),
                    focus,
                    dismiss,
                }
            }),
        }
    }

    /// Lets a managed view scroll its own body while keeping its surrounding chrome in place.
    #[doc(hidden)]
    pub fn with_scroll_body(mut self, min_height: Pixels) -> Self {
        self.scroll_body_min_height = Some(min_height);
        self
    }

    /// Opens the popover after its enabled trigger is first laid out.
    pub fn initially_open(mut self) -> Self {
        self.initially_open = true;
        self
    }
}

fn is_open(id: &ElementId, window: &Window, cx: &App) -> bool {
    cx.try_global::<Triggers>()
        .and_then(|triggers| triggers.0.get(&window.window_handle().window_id()))
        .is_some_and(|trigger| trigger.id == *id)
}

fn popover_focus_lost(reason: OverlayCloseReason, window: &mut Window, cx: &mut App) {
    if reason == OverlayCloseReason::FocusOut
        && !window.last_input_was_keyboard()
        && cx
            .global::<Triggers>()
            .0
            .get(&window.window_handle().window_id())
            .is_some_and(|trigger| trigger.focus.is_focused(window))
    {
        return;
    }
    close_window_overlay(window, cx, reason);
}

fn has_room(window: &Window, cx: &App) -> bool {
    let viewport = window.viewport_size();
    let margins = Space::S8.px(window, cx) * 2.;
    viewport.width > margins && viewport.height > margins
}

fn dismiss_unmounted(window: &mut Window, cx: &mut App) {
    let unmounted = cx
        .try_global::<Triggers>()
        .and_then(|triggers| triggers.0.get(&window.window_handle().window_id()))
        .is_some_and(|trigger| trigger.anchor.upgrade().is_none());
    if unmounted {
        close_window_overlay(window, cx, OverlayCloseReason::TriggerRemoved);
    }
}

impl<T: PopoverTrigger> RenderOnce for Popover<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
        let expanded = is_open(&self.id, window, cx);
        let trigger_focus = self.trigger.popover_focus(window, cx);
        let bounds = use_trigger_anchor(&self.id, window, cx, dismiss_unmounted);
        let id = self.id.clone();
        let scroll_body_min_height = self.scroll_body_min_height;
        let open = {
            let bounds = bounds.clone();
            move |window: &mut Window, cx: &mut App| {
                if is_open(&id, window, cx) {
                    close_window_overlay(window, cx, OverlayCloseReason::Toggle);
                    return;
                }
                if !has_room(window, cx) {
                    return;
                }
                let _group = tracing::info_span!("popover-open", id = %id).entered();
                close_window_overlay(window, cx, OverlayCloseReason::Replaced);
                let before = window.focused(cx);
                let Content {
                    view: entity,
                    focus: view_focus,
                    dismiss,
                } = (self.build)(window, cx);
                // A factory may itself have opened another overlay.
                let built_focus = window.focused(cx);
                close_window_overlay(window, cx, OverlayCloseReason::Replaced);
                if built_focus == before || window.focused(cx) != built_focus {
                    view_focus.focus(window, cx);
                }
                let surface_focus = cx.focus_handle();
                let content_focus = surface_focus.clone();
                let previous = trigger_focus.clone();
                let anchor = bounds.downgrade();
                let fallback = bounds.read(cx).get().unwrap_or_default();
                let surface = ScrollHandle::new();
                if !cx.has_global::<Triggers>() {
                    cx.set_global(Triggers::default());
                    cx.on_window_closed(|cx, window| {
                        cx.global_mut::<Triggers>().0.remove(&window);
                    })
                    .detach();
                }
                cx.global_mut::<Triggers>().0.insert(
                    window_id,
                    OpenTrigger {
                        focus: trigger_focus.clone(),
                        id: id.clone(),
                        surface: surface.clone(),
                        anchor: anchor.clone(),
                    },
                );
                set_window_overlay(
                    window,
                    cx,
                    WindowOverlay {
                        owner: "popover",
                        pending: false,
                        origin: Some(trigger_focus.clone()),
                        focus: vec![surface_focus.clone()],
                        render: Some(OverlayFrame {
                            on_loss: popover_focus_lost,
                            draw: Some(Rc::new(move |window, cx| {
                                if !has_room(window, cx) {
                                    return div().absolute().into_any_element();
                                }
                                draw(
                                    entity.clone(),
                                    &content_focus,
                                    (anchor.clone(), fallback),
                                    (&surface, scroll_body_min_height),
                                    window,
                                    cx,
                                )
                            })),
                        }),
                        close: Rc::new(move |window, cx, reason| {
                            let _keep_subscription = &dismiss;
                            let triggers = cx.default_global::<Triggers>();
                            triggers.0.remove(&window_id);
                            tracing::debug!(reason = reason.as_str(), "closed popover");
                            if reason.restores_focus()
                                && may_restore_overlay_focus([&surface_focus], window, cx)
                            {
                                focus_window_overlay_origin(Some(&previous), window, cx);
                            }
                        }),
                    },
                );
            }
        };
        if self.initially_open && self.trigger.popover_enabled() {
            super::menu::open_on_mount(self.id.clone(), window, cx, open.clone());
        }
        div()
            .on_children_prepainted(move |children, window, cx| {
                update_trigger_anchor(&bounds, children.first().copied(), expanded, window, cx);
            })
            .id(self.id)
            .relative()
            .child(
                self.trigger
                    .render_popover_trigger(expanded, open, window, cx),
            )
    }
}

fn draw(
    entity: gpui::AnyView,
    focus: &FocusHandle,
    (anchor, fallback): (WeakEntity<TriggerAnchor>, Bounds<Pixels>),
    (surface, scroll_body_min_height): (&ScrollHandle, Option<Pixels>),
    window: &Window,
    cx: &App,
) -> AnyElement {
    let current = move |cx: &App| {
        anchor
            .upgrade()
            .and_then(|anchor| anchor.read(cx).get())
            .unwrap_or(fallback)
    };
    let viewport = window.viewport_size();
    let margin = Space::S8.px(window, cx);
    let gap = Space::S2.px(window, cx);
    let max_width = viewport.width - margin * 2.;
    let min_width = surface_min_width(window, cx);
    let initial = current(cx);
    let height = (viewport.height - initial.bottom() - margin - gap)
        .max(initial.top() - margin - gap)
        .max(scroll_body_min_height.unwrap_or(Pixels::ZERO))
        .min(viewport.height - margin * 2.);
    let scroll_body = scroll_body_min_height.is_some();
    let hit = current.clone();
    deferred(WindowPlacement::new(
        div()
            .relative()
            .child(raised_frame(div(), cx).absolute().inset_0())
            .child(
                div()
                    .id("yard-popover")
                    .track_focus(focus)
                    .key_context("YardOverlay")
                    .min_w(min_width)
                    .max_w(max_width)
                    .max_h(height)
                    .when(scroll_body, |surface| surface.flex().flex_col())
                    .when(!scroll_body, |surface| surface.overflow_y_scroll())
                    .track_scroll(surface)
                    .occlude()
                    .on_action(|_: &MenuEscape, window, cx| {
                        close_window_overlay(window, cx, OverlayCloseReason::Escape);
                        cx.stop_propagation();
                    })
                    .on_mouse_down_out(move |event, window, cx| {
                        if !hit(cx).contains(&event.position)
                            && !menu_contains_point(event.position, window, cx)
                        {
                            close_window_overlay(window, cx, OverlayCloseReason::Outside);
                        }
                    })
                    .child(entity),
            ),
        move |size, viewport, cx| {
            let anchor = current(cx);
            let right = viewport.width - margin;
            let bottom = viewport.height - margin;
            let below = anchor.bottom() + gap;
            let above = anchor.top() - gap - size.height;
            let overflow = |y: Pixels| {
                (margin - y).max(Pixels::ZERO) + (y + size.height - bottom).max(Pixels::ZERO)
            };
            let top = if overflow(above) < overflow(below) {
                above
            } else {
                below
            };
            point(
                anchor
                    .left()
                    .clamp(margin, (right - size.width).max(margin)),
                top.clamp(margin, (bottom - size.height).max(margin)),
            )
        },
    ))
    .with_priority(2)
    .into_any_element()
}
