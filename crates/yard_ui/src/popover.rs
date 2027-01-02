use super::menu::{
    TriggerAnchor, WindowPlacement, menu_contains_point, surface_min_width, update_trigger_anchor,
    use_trigger_anchor,
};
use crate::{
    Button, OverlayCloseReason, Space, close_window_overlay, may_restore_overlay_focus,
    modal_layer::{
        OverlayFrame, WindowOverlay, finish_window_overlay, focus_window_overlay_origin,
        set_window_overlay,
    },
    raised_frame,
    theming::MenuEscape,
};
use gpui::{
    A11ySubtreeBuilder, AnyElement, AnyView, App, Bounds, Div, Element, ElementId, Entity,
    FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId,
    ManagedView, ParentElement, Pixels, Point, RenderOnce, ScrollHandle, SharedString, Size,
    Stateful, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, WindowId,
    accesskit::{HasPopup, Node, Role},
    deferred, div, point,
    prelude::FluentBuilder,
    px,
};
use std::{collections::HashMap, rc::Rc};

/// Callback passed to a popover view builder so it can close its own surface.
pub type OnPopoverDismiss = Rc<dyn Fn(&mut Window, &mut App)>;

type BuildView = Rc<dyn Fn(&mut Window, &mut App, OnPopoverDismiss) -> PopoverContent>;
type BuildOnce = Box<dyn FnOnce(&mut Window, &mut App, OnPopoverDismiss) -> PopoverContent>;
type AnchorFn = Rc<dyn Fn(&Window, &App) -> Option<PopupAnchor>>;
type KeepFocusFn = Rc<dyn Fn(&Window, &App) -> bool>;
type WrapSurfaceFn =
    Rc<dyn Fn(Stateful<Div>, AnyView, Bounds<Pixels>, &Window, &App) -> AnyElement>;
type OnCloseFn = Rc<dyn Fn(OverlayCloseReason, FocusHandle, &mut Window, &mut App)>;
type DrawFn = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type CloseFn = Rc<dyn Fn(&mut Window, &mut App, OverlayCloseReason)>;

/// Live geometry and placement for an open popover.
#[derive(Clone, Copy, Debug)]
pub struct PopupAnchor {
    pub bounds: Bounds<Pixels>,
    /// Press inside these bounds does not close the surface as an outside click.
    pub hit: Bounds<Pixels>,
    pub placement: PopupPlacement,
}

/// A popover view, its focus target, and its dismiss subscription.
pub struct PopoverContent {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub dismiss: Subscription,
}

/// How [`open_popover`] handles an overlay or modal opened by the factory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FactoryOverlay {
    Replace,
    Yield,
}

/// Subscribes to `view`'s `DismissEvent` and bundles it for [`open_popover`].
pub fn popover_content<V: ManagedView>(
    view: Entity<V>,
    window: &mut Window,
    cx: &mut App,
    on_dismiss: OnPopoverDismiss,
) -> PopoverContent {
    let focus = view.read(cx).focus_handle(cx);
    let dismiss = window.subscribe(&view, cx, move |_, _: &gpui::DismissEvent, window, cx| {
        on_dismiss(window, cx);
    });
    PopoverContent {
        view: view.into(),
        focus,
        dismiss,
    }
}

/// Parameters for opening a popover in the shared window overlay slot.
pub struct PopoverSpec {
    pub id: ElementId,
    pub trigger: Option<(ElementId, WeakEntity<TriggerAnchor>)>,
    pub factory_overlay: FactoryOverlay,
    pub origin: Option<FocusHandle>,
    pub build: BuildOnce,
    pub anchor: AnchorFn,
    pub keep_focus_out: KeepFocusFn,
    pub wrap_surface: WrapSurfaceFn,
    pub on_close: OnCloseFn,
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

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
        // The inner producer replaces the parent node after prepaint, so restore has_popup here.
        builder.parent_node().set_has_popup(self.popup);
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
struct OpenPopovers(HashMap<WindowId, OpenPopover>);

struct OpenPopover {
    trigger: Option<(ElementId, WeakEntity<TriggerAnchor>)>,
    focus: FocusHandle,
    surface: ScrollHandle,
    keep_focus_out: KeepFocusFn,
}

impl gpui::Global for OpenPopovers {}

fn open_in<'a>(window: &Window, cx: &'a App) -> Option<&'a OpenPopover> {
    cx.try_global::<OpenPopovers>()?
        .0
        .get(&window.window_handle().window_id())
}

pub(super) fn popover_contains_point(position: Point<Pixels>, window: &Window, cx: &App) -> bool {
    open_in(window, cx).is_some_and(|open| open.surface.bounds().contains(&position))
}

fn is_surface_open(surface: &FocusHandle, window: &Window, cx: &App) -> bool {
    open_in(window, cx).is_some_and(|open| open.focus == *surface)
}

fn is_open(id: &ElementId, window: &Window, cx: &App) -> bool {
    open_in(window, cx).is_some_and(|open| open.trigger.as_ref().is_some_and(|(t, _)| t == id))
}

pub(super) fn is_anchor_open(
    anchor: &WeakEntity<TriggerAnchor>,
    window: &Window,
    cx: &App,
) -> bool {
    open_in(window, cx).is_some_and(|open| {
        open.trigger
            .as_ref()
            .is_some_and(|(_, open_anchor)| open_anchor == anchor)
    })
}

pub(super) fn close_for_anchor(
    anchor: &WeakEntity<TriggerAnchor>,
    window: &mut Window,
    cx: &mut App,
    reason: OverlayCloseReason,
) -> bool {
    if is_anchor_open(anchor, window, cx) {
        close_window_overlay(window, cx, reason);
        true
    } else {
        false
    }
}

fn remove_if_open(window_id: WindowId, surface: &FocusHandle, cx: &mut App) {
    if cx
        .try_global::<OpenPopovers>()
        .and_then(|popovers| popovers.0.get(&window_id))
        .is_some_and(|open| open.focus == *surface)
    {
        cx.global_mut::<OpenPopovers>().0.remove(&window_id);
    }
}

/// Closes the open popover (and any menu above it) if `surface` is still open.
pub fn close_popover(
    window: &mut Window,
    cx: &mut App,
    surface: &FocusHandle,
    reason: OverlayCloseReason,
) {
    if is_surface_open(surface, window, cx) {
        close_window_overlay(window, cx, reason);
    }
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
            build: Rc::new(move |window, cx, on_dismiss| {
                popover_content(build(window, cx), window, cx, on_dismiss)
            }),
        }
    }

    /// Lets a managed view scroll its own body while keeping its surrounding chrome in place.
    pub(crate) fn with_scroll_body(mut self, min_height: Pixels) -> Self {
        self.scroll_body_min_height = Some(min_height);
        self
    }

    /// Opens the popover after its enabled trigger is first laid out.
    pub fn initially_open(mut self) -> Self {
        self.initially_open = true;
        self
    }
}

fn popover_focus_lost(reason: OverlayCloseReason, window: &mut Window, cx: &mut App) {
    if reason == OverlayCloseReason::FocusOut
        && open_in(window, cx).is_some_and(|open| (open.keep_focus_out)(window, cx))
    {
        return;
    }
    close_window_overlay(window, cx, reason);
}

pub(super) fn has_room(window: &Window, cx: &App) -> bool {
    let viewport = window.viewport_size();
    let margins = Space::S8.px(window, cx) * 2.;
    viewport.width > margins && viewport.height > margins
}

pub(super) fn dismiss_unmounted(window: &mut Window, cx: &mut App) {
    let unmounted = open_in(window, cx).is_some_and(|open| {
        open.trigger
            .as_ref()
            .is_some_and(|(_, a)| a.upgrade().is_none())
    });
    if unmounted {
        close_window_overlay(window, cx, OverlayCloseReason::TriggerRemoved);
    }
}

fn popover_overlay(
    pending: bool,
    origin: Option<FocusHandle>,
    focus: FocusHandle,
    draw: Option<DrawFn>,
    close: CloseFn,
) -> WindowOverlay {
    WindowOverlay {
        owner: "popover",
        pending,
        origin,
        focus: vec![focus],
        render: Some(OverlayFrame {
            draw,
            on_loss: popover_focus_lost,
        }),
        close,
    }
}

/// Opens a popover view inside the window's shared overlay slot.
pub fn open_popover(spec: PopoverSpec, window: &mut Window, cx: &mut App) -> Option<FocusHandle> {
    let window_id = window.window_handle().window_id();
    close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    let before = window.focused(cx);
    let surface_focus = cx.focus_handle();
    let surface_scroll = ScrollHandle::new();
    let target = surface_focus.clone();
    let on_dismiss: OnPopoverDismiss = Rc::new(move |window, cx| {
        if is_surface_open(&target, window, cx) {
            close_window_overlay(window, cx, OverlayCloseReason::Dismiss);
        }
    });
    let yielding = spec.factory_overlay == FactoryOverlay::Yield;
    if yielding {
        let pending = popover_overlay(
            true,
            spec.origin.clone(),
            surface_focus.clone(),
            None,
            Rc::new(|_, _, _| {}),
        );
        set_window_overlay(window, cx, pending);
    }
    let PopoverContent {
        view,
        focus: view_focus,
        dismiss,
    } = (spec.build)(window, cx, on_dismiss);
    let built_focus = window.focused(cx);
    if !yielding {
        close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    }
    let focus_view = built_focus == before || window.focused(cx) != built_focus;
    let draw = {
        let (focus, scroll, id) = (surface_focus.clone(), surface_scroll.clone(), spec.id);
        let (anchor, wrap) = (spec.anchor, spec.wrap_surface);
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let Some(initial) = anchor(window, cx) else {
                return div().absolute().into_any_element();
            };
            let (viewport, margin) = (window.viewport_size(), initial.placement.margin);
            let hit = anchor.clone();
            let outside_focus = focus.clone();
            // Keep the wheel hitbox over the frame. GPUI counts padding, but
            // not borders, when computing the last reachable scroll position.
            let border = window.pixel_snap(px(1.)); // ui-rules: raised frame outline
            let inner = div()
                .id(id.clone())
                .track_focus(&focus)
                .track_scroll(&scroll)
                .m(-border)
                .p(border)
                .max_w((viewport.width - margin * 2.).max(Pixels::ZERO))
                .max_h((viewport.height - margin * 2.).max(Pixels::ZERO))
                .occlude()
                .on_mouse_down_out(move |event, window, cx| {
                    if !hit(window, cx).is_some_and(|a| a.hit.contains(&event.position))
                        && !menu_contains_point(event.position, window, cx)
                    {
                        close_popover(window, cx, &outside_focus, OverlayCloseReason::Outside);
                    }
                });
            let content = wrap(inner, view.clone(), initial.bounds, window, cx);
            let surface = raised_frame(div(), cx).child(content);
            let live = anchor.clone();
            let placed = WindowPlacement::new(surface, move |size, w, cx| {
                let current = live(w, cx).unwrap_or(initial);
                popup_origin(current.bounds, size, w.viewport_size(), current.placement)
            });
            deferred(placed).with_priority(2).into_any_element()
        })
    };
    let close = {
        let (focus, on_close) = (surface_focus.clone(), spec.on_close);
        Rc::new(move |window: &mut Window, cx: &mut App, reason| {
            let _keep_subscription = &dismiss;
            remove_if_open(window_id, &focus, cx);
            on_close(reason, focus.clone(), window, cx);
        })
    };
    if yielding {
        if !finish_window_overlay(window, cx, &surface_focus, draw, close) {
            return None;
        }
    } else {
        let overlay = popover_overlay(false, spec.origin, surface_focus.clone(), Some(draw), close);
        set_window_overlay(window, cx, overlay);
    }
    if focus_view {
        view_focus.focus(window, cx);
    }
    if !cx.has_global::<OpenPopovers>() {
        cx.set_global(OpenPopovers::default());
        cx.on_window_closed(|cx, window| {
            cx.global_mut::<OpenPopovers>().0.remove(&window);
        })
        .detach();
    }
    let entry = OpenPopover {
        trigger: spec.trigger,
        focus: surface_focus.clone(),
        surface: surface_scroll,
        keep_focus_out: spec.keep_focus_out,
    };
    cx.global_mut::<OpenPopovers>().0.insert(window_id, entry);
    Some(surface_focus)
}

impl<T: PopoverTrigger> RenderOnce for Popover<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let expanded = is_open(&self.id, window, cx);
        let trigger_focus = self.trigger.popover_focus(window, cx);
        let bounds = use_trigger_anchor(&self.id, window, cx, dismiss_unmounted);
        let (id, min_h) = (self.id.clone(), self.scroll_body_min_height);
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
                let anchor = bounds.downgrade();
                let fallback = bounds.read(cx).get().unwrap_or_default();
                let current = {
                    let anchor = anchor.clone();
                    Rc::new(move |cx: &App| {
                        anchor
                            .upgrade()
                            .and_then(|a| a.read(cx).get())
                            .unwrap_or(fallback)
                    })
                };
                let (keep_focus, previous, build) = (
                    trigger_focus.clone(),
                    trigger_focus.clone(),
                    self.build.clone(),
                );
                let scroll_body = min_h.is_some();
                let spec = PopoverSpec {
                    id: "yard-popover".into(),
                    trigger: Some((id.clone(), anchor)),
                    factory_overlay: FactoryOverlay::Replace,
                    origin: Some(trigger_focus.clone()),
                    build: Box::new(move |w, cx, on_dismiss| build(w, cx, on_dismiss)),
                    anchor: Rc::new(move |w, cx| {
                        has_room(w, cx).then(|| {
                            let bounds = current(cx);
                            PopupAnchor {
                                bounds,
                                hit: bounds,
                                placement: PopupPlacement {
                                    side: PopupSide::Below,
                                    align: PopupAlign::Start,
                                    margin: Space::S8.px(w, cx),
                                    gap: Space::S2.px(w, cx),
                                    keep_edge: false,
                                    round: false,
                                },
                            }
                        })
                    }),
                    keep_focus_out: Rc::new(move |w, _| {
                        !w.last_input_was_keyboard() && keep_focus.is_focused(w)
                    }),
                    wrap_surface: {
                        let escape_id = id.clone();
                        Rc::new(move |surface, view, initial, w, cx| {
                            let (viewport, margin, gap) =
                                (w.viewport_size(), Space::S8.px(w, cx), Space::S2.px(w, cx));
                            let height = (viewport.height - initial.bottom() - margin - gap)
                                .max(initial.top() - margin - gap)
                                .max(min_h.unwrap_or(Pixels::ZERO))
                                .min(viewport.height - margin * 2.);
                            let escape_id = escape_id.clone();
                            surface
                                .key_context("YardOverlay")
                                .min_w(surface_min_width(w, cx))
                                .max_h(height)
                                .when(scroll_body, |s| s.flex().flex_col())
                                .when(!scroll_body, |s| s.overflow_y_scroll())
                                .on_action(move |_: &MenuEscape, w, cx| {
                                    if is_open(&escape_id, w, cx) {
                                        close_window_overlay(w, cx, OverlayCloseReason::Escape);
                                        cx.stop_propagation();
                                    }
                                })
                                .child(view)
                                .into_any_element()
                        })
                    },
                    on_close: Rc::new(move |reason, surface_focus, w, cx| {
                        tracing::debug!(reason = reason.as_str(), "closed popover");
                        if reason.restores_focus()
                            && may_restore_overlay_focus([&surface_focus], w, cx)
                        {
                            focus_window_overlay_origin(Some(&previous), w, cx);
                        }
                    }),
                };
                open_popover(spec, window, cx);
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

/// Side of an anchor on which a popup prefers to open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopupSide {
    Below,
    Above,
    Beside,
}

/// Alignment of a popup along the axis perpendicular to its side.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopupAlign {
    Start,
    Center,
    End,
}

/// Placement options used when positioning a popup against its anchor.
#[derive(Clone, Copy, Debug)]
pub struct PopupPlacement {
    pub side: PopupSide,
    pub align: PopupAlign,
    pub margin: Pixels,
    pub gap: Pixels,
    pub keep_edge: bool,
    pub round: bool,
}

fn fit(origin: Pixels, size: Pixels, (low, high): (Pixels, Pixels)) -> Pixels {
    origin.min(high - size).max(low)
}

fn along(
    (start, end): (Pixels, Pixels),
    size: Pixels,
    room: (Pixels, Pixels),
    align: PopupAlign,
) -> Pixels {
    let origin = match align {
        PopupAlign::Start => start,
        PopupAlign::Center => (start + end - size) / 2.,
        PopupAlign::End => end - size,
    };
    fit(origin, size, room)
}

fn outward(
    (start, end): (Pixels, Pixels),
    size: Pixels,
    room: (Pixels, Pixels),
    gap: Pixels,
    after: bool,
) -> Pixels {
    let overflow = |origin: Pixels| {
        (room.0 - origin).max(Pixels::ZERO) + (origin + size - room.1).max(Pixels::ZERO)
    };
    let (preferred, flipped) = if after {
        (end + gap, start - gap - size)
    } else {
        (start - gap - size, end + gap)
    };
    let origin = if overflow(flipped) < overflow(preferred) {
        flipped
    } else {
        preferred
    };
    fit(origin, size, room)
}

/// Places a popup of `size` relative to `anchor`: prefers `side`, flips when
/// the opposite side overflows less, then moves inside the viewport margins.
fn popup_origin(
    anchor: Bounds<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
    at: PopupPlacement,
) -> Point<Pixels> {
    let (x_room, y_room) = (
        (at.margin, viewport.width - at.margin),
        (at.margin, viewport.height - at.margin),
    );
    let x_span = (anchor.left(), anchor.right());
    let y_span = (anchor.top(), anchor.bottom());
    let along_room = |span: (Pixels, Pixels), room: (Pixels, Pixels)| {
        // Keep the anchor edge even inside the margin when requested.
        if at.keep_edge {
            (room.0.min(span.0), room.1.max(span.1))
        } else {
            room
        }
    };
    let origin = match at.side {
        PopupSide::Below => point(
            along(x_span, size.width, along_room(x_span, x_room), at.align),
            outward(y_span, size.height, y_room, at.gap, true),
        ),
        PopupSide::Above => point(
            along(x_span, size.width, along_room(x_span, x_room), at.align),
            outward(y_span, size.height, y_room, at.gap, false),
        ),
        PopupSide::Beside => point(
            outward(x_span, size.width, x_room, at.gap, true),
            along(y_span, size.height, along_room(y_span, y_room), at.align),
        ),
    };
    if at.round {
        point(origin.x.round(), origin.y.round())
    } else {
        origin
    }
}
