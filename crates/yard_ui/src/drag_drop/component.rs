use super::{DropRouteSlot, DropStatus, polite_status, write_status};
use crate::{
    Button, Label, Menu, MenuButton, Space, close_window_overlay, color,
    menu::bounds_probe,
    modal_layer::{close_top_window_overlay, has_window_overlay_root},
    render_menu_overlay,
    theming::OpenMenuButton,
    v_flex,
};
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    AnyView, App, AppContext, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, Global,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, WeakFocusHandle, Window,
    WindowId,
    accesskit::{Action, Node, NodeId, Role, Tree, TreeId, TreeUpdate},
    canvas, div,
    prelude::FluentBuilder as _,
};
use std::{
    any::TypeId,
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    marker::PhantomData,
    rc::{Rc, Weak},
};
use tracing::Span;

/// Application identity and kind shared by the target's policy callbacks.
pub struct ComponentPayload {
    pub id: SharedString,
    pub kind: &'static str,
}

/// A typed application reference. Use a marker type for each kind of draggable item.
pub struct DragPayload<T> {
    item: Rc<ComponentPayload>,
    marker: PhantomData<fn() -> T>,
}

impl<T> DragPayload<T> {
    pub fn new(id: impl Into<SharedString>, kind: &'static str) -> Self {
        Self {
            item: Rc::new(ComponentPayload {
                id: id.into(),
                kind,
            }),
            marker: PhantomData,
        }
    }

    pub fn item(&self) -> &ComponentPayload {
        &self.item
    }
}

impl<T> Clone for DragPayload<T> {
    fn clone(&self) -> Self {
        Self {
            item: self.item.clone(),
            marker: PhantomData,
        }
    }
}

/// The application receives this event for either an accepted pointer drop or a menu move.
pub struct ComponentDropped {
    pub payload_id: SharedString,
    pub target_id: SharedString,
}

type Preview<T> = dyn Fn(&DragPayload<T>, Point<Pixels>, &mut App) -> AnyView;

/// A draggable surface with a keyboard-accessible destination menu.
pub struct ComponentDragSource<T> {
    payload: DragPayload<T>,
    preview: Rc<Preview<T>>,
    content: Option<AnyView>,
    targets: Vec<WeakEntity<ComponentDropTarget>>,
    button_id: ElementId,
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
impl<T: 'static> ComponentDragSource<T> {
    /// Builds the compact preview once, when the pointer drag starts.
    pub fn new(
        payload: DragPayload<T>,
        preview: impl Fn(&DragPayload<T>, Point<Pixels>, &mut App) -> AnyView + 'static,
    ) -> Self {
        Self {
            payload,
            preview: Rc::new(preview),
            content: None,
            targets: Vec::new(),
            button_id: "component-move-button".into(),
        }
    }

    pub fn with_content(mut self, content: AnyView) -> Self {
        self.content = Some(content);
        self
    }

    /// Only compatible destinations mounted in this window appear in the menu.
    pub fn with_move_targets(
        mut self,
        targets: impl IntoIterator<Item = Entity<ComponentDropTarget>>,
    ) -> Self {
        self.targets = targets
            .into_iter()
            .map(|target| target.downgrade())
            .collect();
        self
    }

    fn move_button(&self, cx: &App) -> MenuButton {
        MenuButton::new(
            self.button_id.clone(),
            yard_i18n::t(cx, "yard_ui.component_move_to"),
        )
    }

    fn menu(&self, window: &Window, cx: &App, origin: &MoveOrigin) -> Menu {
        let window = window.window_handle().window_id();
        let mut menu = Menu::new("component-move-destinations");
        let mut has_entries = false;
        for target in self.targets.iter().filter_map(WeakEntity::upgrade) {
            let destination = target.read(cx);
            if destination.mount(window).is_none()
                || !destination.accepts_type::<T>()
                || !(destination.hover_check)(self.payload.item())
            {
                continue;
            }
            let item = self.payload.item.clone();
            let target = target.downgrade();
            let origin = origin.clone();
            menu = menu.entry(destination.label.clone(), move |window, cx| {
                let _ = target.update(cx, |destination, cx| {
                    let span = drag_span();
                    let _entered = span.enter();
                    let window_id = window.window_handle().window_id();
                    if let Some(mount) = destination.mount(window_id) {
                        if let Some(present) = origin.present.upgrade() {
                            present.set(false);
                        }
                        mount.restore_focus.replace(Some(origin.clone()));
                    }
                    let result = destination.receive::<T>(&item, window_id, cx);
                    finish_drag(&span, result);
                    window.refresh();
                });
            });
            has_entries = true;
        }
        if !has_entries {
            menu = menu.header(yard_i18n::t(cx, "yard_ui.no_items"));
        }
        menu
    }

    #[doc(hidden)]
    pub fn debug_a11y_snapshot(&self, window: &Window, cx: &App) -> TreeUpdate {
        let root_id = NodeId(0);
        let button_id = NodeId(u64::MAX);
        let mut group = Node::new(Role::Group);
        let mut button = self.move_button(cx).a11y_node(window, cx);
        let expanded = button.is_expanded().unwrap_or(false);
        button.add_action(Action::Click);
        let mut children = vec![button_id];
        let mut focus = button_id;
        let mut nodes = vec![(button_id, button)];
        if expanded && let Some((menu_id, menu, rows)) = Menu::a11y_nodes(window, cx) {
            focus = menu_id;
            children.push(menu_id);
            nodes.push((menu_id, menu));
            nodes.extend(rows);
        }
        group.set_children(children);
        nodes.push((root_id, group));
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(root_id)),
            tree_id: TreeId::ROOT,
            focus,
        }
    }
}

impl<T: 'static> Render for ComponentDragSource<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
        // GPUI dispatches unfocused keys above the root view. Start normal tab traversal there.
        window.use_keyed_state("component-drag-tab", cx, |_, cx| {
            cx.intercept_keystrokes(move |event, window, cx| {
                let key = &event.keystroke;
                if window.window_handle().window_id() == window_id
                    && window.focused(cx).is_none()
                    && !has_window_overlay_root(window, cx)
                    && key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                    && !key.modifiers.function
                {
                    if key.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    if window.focused(cx).is_some() {
                        cx.stop_propagation();
                    }
                }
            })
        });
        let present = window
            .use_keyed_state("component-source-presence", cx, |_, _| {
                Rc::new(Cell::new(false))
            })
            .read(cx)
            .clone();
        let preview = self.preview.clone();
        let source = cx.weak_entity();
        self.button_id = ("component-move-button", cx.entity_id()).into();
        let expanded = self
            .move_button(cx)
            .a11y_node(window, cx)
            .is_expanded()
            .unwrap_or(false);
        let trigger = Button::new(
            self.button_id.clone(),
            yard_i18n::t(cx, "yard_ui.component_move_to"),
        )
        .aria_expanded(expanded);
        let focus = trigger.control_focus(window, cx);
        let origin = MoveOrigin {
            focus: focus.downgrade(),
            present: Rc::downgrade(&present),
        };
        let bounds = Rc::new(Cell::new(Default::default()));
        let anchor = bounds.clone();
        let trigger_id = self.button_id.clone();
        let open = move |window: &mut Window, cx: &mut App| {
            if let Some(source) = source.upgrade() {
                if source
                    .read(cx)
                    .move_button(cx)
                    .a11y_node(window, cx)
                    .is_expanded()
                    == Some(true)
                {
                    close_top_window_overlay(window, cx, "toggle");
                    cx.stop_propagation();
                    return;
                }
                close_window_overlay(window, cx, "replaced");
                focus.focus(window, cx);
                source.read(cx).menu(window, cx, &origin).open_at(
                    window,
                    cx,
                    anchor.get(),
                    "button",
                    Some(trigger_id.clone()),
                );
            }
            cx.stop_propagation();
        };
        let button = div()
            .id("component-move-trigger")
            .key_context("YardMenuButton")
            .relative()
            .self_start()
            .on_action({
                let open = open.clone();
                move |_: &OpenMenuButton, window, cx| open(window, cx)
            })
            .child(
                trigger
                    .on_click(open)
                    .render_control(window, cx, |button, _, _| button)
                    .into_any_element(),
            )
            .child(bounds_probe(bounds));
        let surface = div()
            .id("component-drag-surface")
            .debug_selector(|| "component-drag-source".to_owned())
            .flex_1()
            .w_full()
            .cursor_grab()
            .on_drag(
                PointerDrag {
                    payload: self.payload.clone(),
                    origin: window_id,
                    source: Rc::downgrade(&present),
                    lifecycle: OnceCell::new(),
                },
                move |drag, offset, _, cx| drag.start(offset, preview.as_ref(), cx),
            )
            .children(self.content.clone())
            .when(self.content.is_none(), |surface| {
                surface.child(Label::new(self.payload.item().kind))
            });

        let root = v_flex()
            .id("component-drag")
            .relative()
            .gap(Space::S4.rems(cx))
            .size_full()
            .child(
                canvas(move |_, _, _| present.set(true), |_, (), _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(surface)
            .child(button);

        if expanded && (!has_window_overlay_root(window, cx) || LocalMenuHosts::owns(window_id, cx))
        {
            // Standalone GPUI windows also need to render the shared menu and restore trigger focus.
            let focus = window
                .use_keyed_state("component-move-overlay", cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone();
            let hosts = &mut cx.default_global::<LocalMenuHosts>().0;
            hosts.retain(|_, focus| focus.upgrade().is_some());
            hosts.insert(window_id, focus.downgrade());
            return root
                .track_focus(&focus)
                .child(render_menu_overlay(&focus, window, cx));
        }
        root
    }
}

#[derive(Default)]
struct LocalMenuHosts(HashMap<WindowId, WeakFocusHandle>);

impl Global for LocalMenuHosts {}

impl LocalMenuHosts {
    fn owns(window: WindowId, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|hosts| hosts.0.get(&window))
            .and_then(WeakFocusHandle::upgrade)
            .is_some()
    }
}

#[derive(Clone)]
struct MoveOrigin {
    focus: WeakFocusHandle,
    present: Weak<Cell<bool>>,
}

struct PointerDrag<T> {
    payload: DragPayload<T>,
    origin: WindowId,
    source: Weak<Cell<bool>>,
    lifecycle: OnceCell<Rc<DragLifecycle>>,
}

impl<T> PointerDrag<T> {
    fn start(
        &self,
        offset: Point<Pixels>,
        preview: &Preview<T>,
        cx: &mut App,
    ) -> Entity<DragPreview> {
        let span = drag_span();
        if let Some(source) = self.source.upgrade() {
            source.set(false);
        }
        let origin = self.origin;
        let lifecycle = Rc::new(DragLifecycle {
            span: span.clone(),
            result: Cell::new("cancelled"),
            cancelled: Cell::new(false),
            hovered: RefCell::new(None),
            _escape: cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape"
                    && window.window_handle().window_id() == origin
                    && cx.stop_active_drag(window)
                {
                    cx.stop_propagation();
                }
            }),
        });
        let session = Rc::downgrade(&lifecycle);
        let _ = self.lifecycle.set(lifecycle);
        span.in_scope(|| {
            let view = preview(&self.payload, offset, cx);
            cx.new(|_| DragPreview {
                view,
                session,
                source: self.source.clone(),
                origin,
            })
        })
    }
}

struct DragPreview {
    view: AnyView,
    session: Weak<DragLifecycle>,
    source: Weak<Cell<bool>>,
    origin: WindowId,
}

impl Render for DragPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.window_handle().window_id() != self.origin {
            return div().into_any_element();
        }
        let Some(session) = self.session.upgrade() else {
            return div().into_any_element();
        };
        // GPUI prepaints the window before asking for the preview and temporarily owns the drag
        // while we build it. Omit the preview now and stop that same drag after drawing.
        let source_present = self
            .source
            .upgrade()
            .is_some_and(|source| source.replace(false));
        let hovered = session.hovered.take();
        let target_present = hovered
            .as_ref()
            .is_none_or(|target| target.upgrade().is_some_and(|target| target.replace(false)));
        if session.cancelled.get() || !source_present || !target_present {
            session.cancelled.set(true);
            let session = self.session.clone();
            let source = self.source.clone();
            window.defer(cx, move |window, cx| {
                if let Some(session) = session.upgrade() {
                    if source.upgrade().is_none()
                        || hovered
                            .as_ref()
                            .is_some_and(|target| target.upgrade().is_none())
                    {
                        cx.stop_active_drag(window);
                    } else {
                        // A cached subtree can reuse its prepaint. Refresh a mounted subtree
                        // to verify its presence without cancelling the gesture.
                        session.cancelled.set(false);
                        session.hovered.replace(hovered);
                        window.refresh();
                    }
                }
            });
            div().into_any_element()
        } else {
            self.view.clone().into_any_element()
        }
    }
}

struct DragLifecycle {
    span: Span,
    result: Cell<&'static str>,
    cancelled: Cell<bool>,
    hovered: RefCell<Option<Weak<Cell<bool>>>>,
    _escape: Subscription,
}

impl Drop for DragLifecycle {
    fn drop(&mut self) {
        // GPUI drops its drag value on delivery, Escape, or an unhandled mouse release.
        self.span
            .in_scope(|| finish_drag(&self.span, self.result.get()));
    }
}

fn drag_span() -> Span {
    tracing::info_span!("component-drag", result = tracing::field::Empty)
}

fn finish_drag(span: &Span, result: &str) {
    span.record("result", result);
    tracing::debug!(result, "component drag complete");
}

type HoverCheck = dyn Fn(&ComponentPayload) -> bool;
type DropCheck = dyn Fn(&ComponentPayload) -> Result<(), SharedString>;
type BindDrop = fn(Stateful<Div>, &DropSurface) -> Stateful<Div>;

/// A labelled destination that declares supported types and checks application policy.
pub struct ComponentDropTarget {
    id: SharedString,
    label: SharedString,
    accepted: HashMap<TypeId, BindDrop>,
    hover_check: Rc<HoverCheck>,
    drop_check: Box<DropCheck>,
    content: Option<AnyView>,
    mounts: HashMap<WindowId, Weak<Mount>>,
}

impl EventEmitter<ComponentDropped> for ComponentDropTarget {}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
impl ComponentDropTarget {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            accepted: HashMap::new(),
            hover_check: Rc::new(|_| true),
            drop_check: Box::new(|_| Ok(())),
            content: None,
            mounts: HashMap::new(),
        }
    }

    pub fn accepts<T: 'static>(mut self) -> Self {
        self.accepted
            .insert(TypeId::of::<PointerDrag<T>>(), DropSurface::bind::<T>);
        self
    }

    pub fn with_hover_check(mut self, check: impl Fn(&ComponentPayload) -> bool + 'static) -> Self {
        self.hover_check = Rc::new(check);
        self
    }

    pub fn with_drop_check<E: Into<SharedString>>(
        mut self,
        check: impl Fn(&ComponentPayload) -> Result<(), E> + 'static,
    ) -> Self {
        self.drop_check = Box::new(move |item| check(item).map_err(Into::into));
        self
    }

    pub fn with_content(mut self, content: AnyView) -> Self {
        self.content = Some(content);
        self
    }

    fn accepts_type<T: 'static>(&self) -> bool {
        self.accepted.contains_key(&TypeId::of::<PointerDrag<T>>())
    }

    fn mount(&self, window: WindowId) -> Option<Rc<Mount>> {
        self.mounts.get(&window).and_then(Weak::upgrade)
    }

    fn receive<T: 'static>(
        &self,
        item: &ComponentPayload,
        window: WindowId,
        cx: &mut Context<Self>,
    ) -> &'static str {
        let Some(mount) = self.mount(window) else {
            return "cancelled";
        };
        let (status, result) = if !self.accepts_type::<T>() || !(self.hover_check)(item) {
            tracing::info!(reason = "ineligible", "component drop refused");
            (
                yard_i18n::t(cx, "yard_ui.component_move_unavailable"),
                "cancelled",
            )
        } else {
            match (self.drop_check)(item) {
                Ok(()) => {
                    cx.emit(ComponentDropped {
                        payload_id: item.id.clone(),
                        target_id: self.id.clone(),
                    });
                    (
                        yard_i18n::t_with(
                            cx,
                            "yard_ui.component_move_complete",
                            &[("destination", self.label.as_str())],
                        ),
                        "dropped",
                    )
                }
                Err(reason) => {
                    tracing::info!(reason = "target-policy", "component drop refused");
                    (reason, "cancelled")
                }
            }
        };
        mount.status.publish(status);
        cx.notify();
        result
    }

    #[doc(hidden)]
    pub fn debug_a11y_snapshot(&self, window: &Window, _: &App) -> TreeUpdate {
        let (revision, status) = self
            .mount(window.window_handle().window_id())
            .map_or_else(<(u64, SharedString)>::default, |mount| {
                mount.status.latest()
            });
        let group_id = NodeId(0);
        let status_id = NodeId(revision.wrapping_add(1));
        let mut group = Node::new(Role::Group);
        group.set_label(self.label.as_str());
        group.set_children(vec![status_id]);
        let mut node = Node::new(Role::Status);
        write_status(&mut node, &status);
        TreeUpdate {
            nodes: vec![(group_id, group), (status_id, node)],
            tree: Some(Tree::new(group_id)),
            tree_id: TreeId::ROOT,
            focus: group_id,
        }
    }
}

struct Mount {
    status: DropStatus<SharedString>,
    hovered: Cell<bool>,
    present: Rc<Cell<bool>>,
    focus: FocusHandle,
    restore_focus: RefCell<Option<MoveOrigin>>,
}

struct DropSurface {
    target: WeakEntity<ComponentDropTarget>,
    hover_check: Rc<HoverCheck>,
    over: Rc<Cell<bool>>,
    present: Rc<Cell<bool>>,
    route: DropRouteSlot,
}

impl DropSurface {
    fn bind<T: 'static>(element: Stateful<Div>, surface: &Self) -> Stateful<Div> {
        let target = surface.target.clone();
        let hover_check = surface.hover_check.clone();
        let over = surface.over.clone();
        let present = surface.present.clone();
        let route = surface.route.clone();
        let kind = TypeId::of::<PointerDrag<T>>();
        element
            .drag_over::<PointerDrag<T>>({
                let route = route.clone();
                move |mut style, drag, window, cx| {
                    if drag.origin == window.window_handle().window_id()
                        && let Some(session) = drag.lifecycle.get()
                        && !session.cancelled.get()
                        && route.is_destination(kind, window, cx)
                    {
                        present.set(false);
                        session.hovered.replace(Some(Rc::downgrade(&present)));
                        if hover_check(drag.payload.item()) {
                            over.set(true);
                            if let (Some(background), Some(border)) = (
                                color("drop_target_background", cx),
                                color("drop_target_border", cx),
                            ) {
                                style = style.bg(background).border_color(border);
                            }
                        }
                    }
                    style
                }
            })
            .on_drop::<PointerDrag<T>>(move |drag, window, cx| {
                let window_id = window.window_handle().window_id();
                if drag.origin == window_id
                    && let Some(lifecycle) = drag.lifecycle.get()
                    && !lifecycle.cancelled.get()
                    && route.is_destination(kind, window, cx)
                {
                    let _ = target.update(cx, |target, cx| {
                        let result = lifecycle
                            .span
                            .in_scope(|| target.receive::<T>(drag.payload.item(), window_id, cx));
                        lifecycle.result.set(result);
                    });
                }
            })
    }
}

impl Render for ComponentDropTarget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = window
            .use_keyed_state(("component-drop-mount", cx.entity_id()), cx, |_, cx| {
                Rc::new(Mount {
                    status: DropStatus::default(),
                    hovered: Cell::default(),
                    present: Rc::new(Cell::new(false)),
                    focus: cx.focus_handle(),
                    restore_focus: RefCell::default(),
                })
            })
            .read(cx)
            .clone();
        self.mounts.retain(|_, state| state.strong_count() != 0);
        self.mounts
            .insert(window.window_handle().window_id(), Rc::downgrade(&state));
        let entity = cx.entity_id();
        let (revision, status) = state
            .status
            .next(window, cx, entity)
            .unwrap_or_else(|| state.status.latest());
        let surface = DropSurface {
            target: cx.weak_entity(),
            hover_check: self.hover_check.clone(),
            over: Rc::new(Cell::new(false)),
            present: state.present.clone(),
            route: DropRouteSlot::default(),
        };
        let over = surface.over.clone();
        let border = color("border_variant", cx).unwrap_or_else(|| crate::palette(cx).border);
        let root = v_flex()
            .id(self.id.clone())
            .role(Role::Group)
            .track_focus(&state.focus)
            .aria_label(self.label.clone())
            .relative()
            .items_start()
            .p(Space::S8.rems(cx))
            .gap(Space::S4.rems(cx))
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(
                canvas(
                    {
                        let present = state.present.clone();
                        move |_, _, _| present.set(true)
                    },
                    {
                        let state = state.clone();
                        move |_, (), window, cx| {
                            if let Some(origin) = state.restore_focus.take() {
                                let focus = origin
                                    .present
                                    .upgrade()
                                    .filter(|present| present.get())
                                    .and_then(|_| origin.focus.upgrade())
                                    .unwrap_or_else(|| state.focus.clone());
                                window.defer(cx, move |window, cx| focus.focus(window, cx));
                            }
                            let hovered = over.replace(false);
                            if state.hovered.replace(hovered) != hovered {
                                tracing::trace!(hovered, "component drop hover changed");
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(Label::new(self.label.clone()))
            .child(polite_status(status, revision, window, cx))
            .children(self.content.clone());
        let element = self
            .accepted
            .values()
            .fold(root, |root, bind| bind(root, &surface));
        surface
            .route
            .wrap(element, self.accepted.keys().copied().collect())
    }
}
