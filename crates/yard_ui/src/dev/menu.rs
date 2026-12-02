use super::popover::popover_contains_point;
use crate::{
    Icon, IconId, IconSize, WindowOverlay, close_top_window_overlay, close_window_overlay,
    focus_window_overlay_origin, set_window_overlay, set_window_overlay_above, theming::*,
    window_overlay_contains_focus, window_overlay_has_child, window_overlay_origin,
    window_overlay_origin_for,
};
use gpui::{
    Action, AnyElement, App, Bounds, Display, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement,
    Pixels, Point, Position, RenderOnce, ScrollHandle, SharedString, Size,
    StatefulInteractiveElement, Style, Styled, Window,
    accesskit::{HasPopup, Node, NodeId, Role, Toggled},
    canvas, deferred, div, point,
    prelude::FluentBuilder,
    px,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};
use theme::ActiveTheme;

#[doc(hidden)]
pub type MenuAccessibility = (NodeId, Node, Vec<(NodeId, Node)>);

type Activate = Rc<dyn Fn(&mut Window, &mut App)>;
type RunItem = Box<dyn FnOnce(&mut Window, &mut App, &tracing::Span)>;
type ContextMenuContent = (Menu, Option<Bounds<Pixels>>);
const ROW_HEIGHT: Pixels = px(28.);

enum ItemKind {
    Entry(Activate),
    Action(Box<dyn Action>, Option<FocusHandle>),
    Check(bool, Activate),
    Header,
    Separator,
    Submenu(Menu),
}

struct Item {
    label: SharedString,
    kind: ItemKind,
    disabled: bool,
    icon: Option<IconId>,
}

impl Item {
    fn selectable(&self) -> bool {
        !self.disabled && !matches!(self.kind, ItemKind::Header | ItemKind::Separator)
    }
}

/// A menu drawn in the window's overlay.
pub struct Menu {
    id: ElementId,
    items: Vec<Item>,
    pub(super) text_origin: Option<FocusHandle>,
}

impl Menu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            text_origin: None,
        }
    }

    fn push(mut self, label: impl Into<SharedString>, kind: ItemKind, disabled: bool) -> Self {
        self.items.push(Item {
            label: label.into(),
            kind,
            disabled,
            icon: None,
        });
        self
    }

    pub fn entry(
        self,
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.push(label, ItemKind::Entry(Rc::new(run)), false)
    }

    pub fn action(
        self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        focus: Option<FocusHandle>,
    ) -> Self {
        self.action_disabled(label, action, focus, false)
    }

    pub fn action_disabled(
        self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        focus: Option<FocusHandle>,
        disabled: bool,
    ) -> Self {
        self.push(label, ItemKind::Action(action, focus), disabled)
    }

    pub fn check(
        self,
        label: impl Into<SharedString>,
        checked: bool,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.push(label, ItemKind::Check(checked, Rc::new(run)), false)
    }

    pub fn header(self, label: impl Into<SharedString>) -> Self {
        self.push(label, ItemKind::Header, false)
    }

    pub fn separator(self) -> Self {
        self.push("", ItemKind::Separator, false)
    }

    pub fn submenu(self, label: impl Into<SharedString>, build: impl FnOnce(Menu) -> Menu) -> Self {
        let menu = build(Self::new("submenu"));
        self.push(label, ItemKind::Submenu(menu), false)
    }

    /// Sets an icon on the preceding item.
    pub fn icon(mut self, icon: impl Into<IconId>) -> Self {
        if let Some(item) = self.items.last_mut() {
            item.icon = Some(icon.into());
        }
        self
    }

    /// Disables the preceding item.
    pub fn disabled(mut self, disabled: bool) -> Self {
        if let Some(item) = self.items.last_mut() {
            item.disabled = disabled;
        }
        self
    }

    pub fn open(self, window: &mut Window, cx: &mut App, position: Point<Pixels>) {
        self.open_at(
            window,
            cx,
            Bounds {
                origin: position,
                size: Default::default(),
            },
            "extension",
            None,
        );
    }

    pub(super) fn open_at(
        self,
        window: &mut Window,
        cx: &mut App,
        anchor: Bounds<Pixels>,
        via: &'static str,
        trigger: Option<ElementId>,
    ) {
        let _group = tracing::info_span!("menu-open", id = %self.id, via).entered();
        // Menu buttons retain their overlay replacement behavior.
        let in_popover = trigger.is_none()
            && self.text_origin.as_ref().map_or_else(
                || popover_contains_point(anchor.origin, window, cx),
                |origin| window_overlay_contains_focus("popover", origin, window, cx),
            );
        let previous = if in_popover {
            if window_overlay_has_child("popover", window, cx) {
                close_top_window_overlay(window, cx, "replaced");
            }
            self.text_origin.clone().or_else(|| window.focused(cx))
        } else {
            close_window_overlay(window, cx, "replaced");
            window_overlay_origin(window, cx)
        };
        let focus = cx.focus_handle();
        let sub_focus = cx.focus_handle();
        let selected = self.items.iter().position(Item::selectable);
        let state = Rc::new(RefCell::new(OpenMenu {
            menu: self,
            anchor,
            element_anchor: matches!(via, "keyboard" | "accessibility"),
            focus: focus.clone(),
            sub_focus: sub_focus.clone(),
            scroll: ScrollHandle::new(),
            sub_scroll: ScrollHandle::new(),
            selected,
            sub: None,
            hover: 0,
            trigger,
        }));
        if !cx.has_global::<Menus>() {
            cx.set_global(Menus::default());
            cx.on_window_closed(|cx, id| {
                cx.global_mut::<Menus>().0.remove(&id);
            })
            .detach();
        }
        cx.global_mut::<Menus>()
            .0
            .insert(window.window_handle().window_id(), Rc::downgrade(&state));
        let closing_focus = focus.clone();
        let overlay = WindowOverlay {
            owner: "menu",
            pending: false,
            origin: previous.clone(),
            focus: vec![focus.clone(), sub_focus.clone()],
            render: Some(Rc::new(move |window, cx| draw(&state, window, cx))),
            close: Rc::new(move |window, cx, reason| {
                tracing::debug!(reason, "closed menu");
                cx.default_global::<Menus>()
                    .0
                    .remove(&window.window_handle().window_id());
                if reason != "outside"
                    && (closing_focus.contains_focused(window, cx)
                        || sub_focus.contains_focused(window, cx))
                {
                    focus_window_overlay_origin(previous.as_ref(), window, cx);
                }
            }),
        };
        if in_popover {
            set_window_overlay_above(window, cx, "popover", overlay);
        } else {
            set_window_overlay(window, cx, overlay);
        }
        focus.focus(window, cx);
    }

    #[doc(hidden)]
    pub fn a11y_nodes(window: &Window, cx: &App) -> Option<MenuAccessibility> {
        let state = active(window, cx)?;
        let state = state.borrow();
        let mut root = Node::new(Role::Menu);
        let rows: Vec<_> = state
            .menu
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                (
                    NodeId(index as u64 + 2),
                    item_node(
                        item,
                        state.sub.is_some_and(|(parent, _)| parent == index),
                        window,
                        cx,
                    ),
                )
            })
            .collect();
        root.set_children(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        if let Some(index) = state.selected {
            root.set_active_descendant(rows[index].0);
        }
        Some((NodeId(1), root, rows))
    }
}

#[derive(Default)]
struct Menus(std::collections::HashMap<gpui::WindowId, Weak<RefCell<OpenMenu>>>);
impl gpui::Global for Menus {}

struct OpenMenu {
    menu: Menu,
    anchor: Bounds<Pixels>,
    element_anchor: bool,
    focus: FocusHandle,
    sub_focus: FocusHandle,
    scroll: ScrollHandle,
    sub_scroll: ScrollHandle,
    selected: Option<usize>,
    sub: Option<(usize, Option<usize>)>,
    hover: usize,
    trigger: Option<ElementId>,
}

pub(super) fn focused_text_menu(
    origin: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Option<[FocusHandle; 2]> {
    let menu = active(window, cx)?;
    let menu = menu.borrow();
    if menu.menu.text_origin.as_ref() == Some(origin)
        && (menu.focus.contains_focused(window, cx) || menu.sub_focus.contains_focused(window, cx))
    {
        Some([menu.focus.clone(), menu.sub_focus.clone()])
    } else {
        None
    }
}

pub(super) fn menu_contains_point(position: Point<Pixels>, window: &Window, cx: &App) -> bool {
    active(window, cx).is_some_and(|state| {
        let state = state.borrow();
        state.scroll.bounds().contains(&position)
            || (state.sub.is_some() && state.sub_scroll.bounds().contains(&position))
    })
}

fn active(window: &Window, cx: &App) -> Option<Rc<RefCell<OpenMenu>>> {
    cx.try_global::<Menus>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()
}

fn shortcut(item: &Item, window: &Window, cx: &App) -> Option<String> {
    let ItemKind::Action(action, focus) = &item.kind else {
        return None;
    };
    let binding = match focus {
        Some(focus) => window.highest_precedence_binding_for_action_in(action.as_ref(), focus),
        None => window.highest_precedence_binding_for_action(action.as_ref()),
    }?;
    Some(
        binding
            .keystrokes()
            .iter()
            .map(|key| key.display(cx.platform_info().os).to_string())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn item_node(item: &Item, expanded: bool, window: &Window, cx: &App) -> Node {
    let mut node = Node::new(match item.kind {
        ItemKind::Check(..) => Role::MenuItemCheckBox,
        ItemKind::Header => Role::Heading,
        ItemKind::Separator => Role::Splitter,
        _ => Role::MenuItem,
    });
    if !item.label.is_empty() {
        node.set_label(item.label.to_string());
    }
    if item.disabled {
        node.set_disabled();
    }
    if item.selectable() {
        node.add_action(gpui::accesskit::Action::Click);
    }
    if let Some(keys) = shortcut(item, window, cx) {
        node.set_keyboard_shortcut(keys);
    }
    match item.kind {
        ItemKind::Check(checked, _) => node.set_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        }),
        ItemKind::Submenu(_) => {
            node.set_has_popup(HasPopup::Menu);
            node.set_expanded(expanded);
        }
        _ => {}
    }
    node
}

fn open_sub(state: &mut OpenMenu, index: usize, window: &mut Window, cx: &mut App) {
    if let ItemKind::Submenu(menu) = &state.menu.items[index].kind
        && state.sub.is_none_or(|(parent, _)| parent != index)
    {
        state.selected = Some(index);
        state.sub = Some((index, menu.items.iter().position(Item::selectable)));
        state.sub_scroll = ScrollHandle::new();
        state.sub_focus.focus(window, cx);
    }
}

fn close_sub(state: &mut OpenMenu, return_to_parent: bool, window: &mut Window, cx: &mut App) {
    if let Some((parent, _)) = state.sub.take() {
        if return_to_parent {
            state.selected = Some(parent);
        }
        state.focus.focus(window, cx);
    }
}

fn move_selection(state: &mut OpenMenu, command: &str) {
    let (items, selected, scroll) = if let Some((parent, selected)) = state.sub.as_mut()
        && let ItemKind::Submenu(menu) = &state.menu.items[*parent].kind
    {
        (&menu.items, selected, &state.sub_scroll)
    } else {
        (&state.menu.items, &mut state.selected, &state.scroll)
    };
    let len = items.len();
    if len == 0 {
        return;
    }
    let current = selected.unwrap_or(len - 1);
    let indices = 1..=len;
    *selected = match command {
        "home" => (0..len).find(|i| items[*i].selectable()),
        "end" => (0..len).rfind(|i| items[*i].selectable()),
        "up" => indices
            .map(|step| (current + len - step) % len)
            .find(|i| items[*i].selectable()),
        "down" => indices
            .map(|step| (current + step) % len)
            .find(|i| items[*i].selectable()),
        prefix => indices
            .map(|step| (current + step) % len)
            .find(|i| items[*i].selectable() && items[*i].label.to_lowercase().starts_with(prefix))
            .or(*selected),
    };
    if let Some(index) = *selected {
        scroll.scroll_to_item(index);
    }
    tracing::trace!("moved menu selection");
}

fn activate(
    state: &Rc<RefCell<OpenMenu>>,
    index: usize,
    submenu: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (id, run) = {
        let mut state = state.borrow_mut();
        let menu = if submenu
            && let Some((parent, _)) = state.sub
            && let ItemKind::Submenu(menu) = &state.menu.items[parent].kind
        {
            menu
        } else {
            &state.menu
        };
        let Some(item) = menu.items.get(index).filter(|item| item.selectable()) else {
            return;
        };
        let run: RunItem = match &item.kind {
            ItemKind::Entry(run) | ItemKind::Check(_, run) => {
                let run = run.clone();
                Box::new(move |window, cx, _| run(window, cx))
            }
            ItemKind::Action(action, focus) => {
                let action = action.boxed_clone();
                let focus = focus.clone();
                Box::new(move |window, cx, span| match focus {
                    Some(focus) => focus.dispatch_action(action.as_ref(), window, cx),
                    None => {
                        // GPUI queues dispatch on the same FIFO as App::defer.
                        // Enter and exit the span on either side of that dispatch.
                        let entered = Rc::new(RefCell::new(None));
                        let guard = entered.clone();
                        let span = span.clone();
                        cx.defer(move |_| *guard.borrow_mut() = Some(span.entered()));
                        window.dispatch_action(action, cx);
                        cx.defer(move |_| drop(entered.take()));
                    }
                })
            }
            ItemKind::Submenu(_) if !submenu => {
                open_sub(&mut state, index, window, cx);
                window.refresh();
                return;
            }
            _ => return,
        };
        (state.menu.id.clone(), run)
    };
    let span = tracing::info_span!("menu-run", id = %id, item = index);
    let _group = span.enter();
    close_top_window_overlay(window, cx, "run");
    run(window, cx, &span);
}

fn key(command: &str, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    let Some(state) = active(window, cx) else {
        return;
    };
    state.borrow_mut().hover += 1;
    match command {
        "escape" if state.borrow().sub.is_none() => close_top_window_overlay(window, cx, "escape"),
        "tab" => close_top_window_overlay(window, cx, "tab"),
        "escape" | "left" => close_sub(&mut state.borrow_mut(), true, window, cx),
        "right" => {
            let mut menu = state.borrow_mut();
            if menu.sub.is_none()
                && let Some(index) = menu.selected
            {
                open_sub(&mut menu, index, window, cx);
            }
        }
        "run" => {
            let (selected, submenu) = {
                let state = state.borrow();
                state
                    .sub
                    .map_or((state.selected, false), |(_, item)| (item, true))
            };
            if let Some(index) = selected {
                activate(&state, index, submenu, window, cx);
            }
        }
        other => move_selection(&mut state.borrow_mut(), other),
    }
    cx.stop_propagation();
    window.refresh();
}

pub(super) fn bounds_probe(bounds: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// Places a surface in window coordinates once its layout size is known.
pub(super) struct WindowPlacement<F> {
    child: AnyElement,
    origin: F,
}

impl<F: Fn(Size<Pixels>, Size<Pixels>) -> Point<Pixels>> WindowPlacement<F> {
    pub(super) fn new(child: impl IntoElement, origin: F) -> Self {
        Self {
            child: child.into_any_element(),
            origin,
        }
    }
}

impl<F: Fn(Size<Pixels>, Size<Pixels>) -> Point<Pixels> + 'static> IntoElement
    for WindowPlacement<F>
{
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<F: Fn(Size<Pixels>, Size<Pixels>) -> Point<Pixels> + 'static> Element for WindowPlacement<F> {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = window.layout_bounds(*child);
        let origin = (self.origin)(bounds.size, window.viewport_size());
        window.with_element_offset(origin - bounds.origin, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

pub(super) fn surface_min_width(viewport: gpui::Size<Pixels>) -> Pixels {
    px(200.).min((viewport.width - px(16.)).max(Pixels::ZERO))
}

fn placement(
    anchor: Bounds<Pixels>,
    width: Pixels,
    height: Pixels,
    viewport: gpui::Size<Pixels>,
    side: bool,
    button: bool,
) -> Point<Pixels> {
    let margin = px(8.);
    let gap = px(2.);
    let right = viewport.width - margin;
    let bottom = viewport.height - margin;
    let x = if side {
        anchor.right() + gap
    } else {
        anchor.left() + gap
    };
    let y = if side {
        anchor.top()
    } else {
        anchor.bottom() + gap
    };
    point(
        (if x + width <= right {
            x
        } else if button {
            anchor.right() - width
        } else {
            anchor.left() - width - gap
        })
        .clamp(margin, (right - width).max(margin)),
        (if side || y + height <= bottom {
            y
        } else {
            anchor.top() - height - gap
        })
        .clamp(margin, (bottom - height).max(margin)),
    )
}

fn draw(state: &Rc<RefCell<OpenMenu>>, window: &mut Window, cx: &mut App) -> gpui::AnyElement {
    let view = state.borrow();
    if !view.focus.contains_focused(window, cx) && !view.sub_focus.contains_focused(window, cx) {
        drop(view);
        close_top_window_overlay(window, cx, "focus-out");
        // Refresh after drawing so already-rendered triggers update expanded state.
        window.defer(cx, |window, _| window.refresh());
        return div().absolute().into_any_element();
    }
    let viewport = window.viewport_size();
    let width = surface_min_width(viewport);
    let available = viewport.height - px(16.);
    let below = viewport.height - px(8.) - (view.anchor.bottom() + px(2.)).max(px(8.));
    let above = (view.anchor.top() - px(2.)).min(viewport.height - px(8.)) - px(8.);
    let outside = below.max(above);
    let overlap = view.element_anchor
        && (outside < ROW_HEIGHT
            || (outside < view.anchor.size.height && height(&view.menu, available) > outside));
    let room = if overlap { available } else { outside };
    if viewport.width <= px(16.) || room <= Pixels::ZERO {
        drop(view);
        close_top_window_overlay(window, cx, "no-room");
        window.defer(cx, |window, _| window.refresh());
        return div().absolute().into_any_element();
    }
    let main_height = height(&view.menu, room);
    let at = if overlap {
        let margin = px(8.);
        let right = viewport.width - margin;
        let bottom = viewport.height - margin;
        point(
            (view.anchor.left() + px(2.)).clamp(margin, (right - width).max(margin)),
            view.anchor
                .top()
                .clamp(margin, (bottom - main_height).max(margin)),
        )
    } else {
        placement(
            view.anchor,
            width,
            main_height,
            viewport,
            false,
            view.trigger.is_some(),
        )
    };
    let child = view.sub.and_then(|(parent, selected)| {
        let ItemKind::Submenu(menu) = &view.menu.items[parent].kind else {
            return None;
        };
        let top = at.y + ROW_HEIGHT * parent as f32 + view.scroll.offset().y;
        let row = Bounds {
            origin: point(at.x, top),
            size: gpui::size(width, ROW_HEIGHT),
        };
        let height = height(menu, available);
        let place = placement(row, width, height, viewport, true, false);
        Some(surface(
            state,
            menu,
            selected,
            true,
            place,
            gpui::size(width, height),
            window,
            cx,
        ))
    });
    let shell = div()
        .absolute()
        .inset_0()
        .id("yard-menu-overlay")
        .key_context("Menu YardOverlay")
        .on_action(|_: &MenuUp, w, cx| key("up", w, cx))
        .on_action(|_: &MenuDown, w, cx| key("down", w, cx))
        .on_action(|_: &MenuHome, w, cx| key("home", w, cx))
        .on_action(|_: &MenuEnd, w, cx| key("end", w, cx))
        .on_action(|_: &MenuRun, w, cx| key("run", w, cx))
        .on_action(|_: &MenuLeft, w, cx| key("left", w, cx))
        .on_action(|_: &MenuRight, w, cx| key("right", w, cx))
        .on_action(|_: &MenuEscape, w, cx| key("escape", w, cx))
        .on_action(|_: &MenuTab, w, cx| key("tab", w, cx))
        .on_key_down(|event, w, cx| {
            let stroke = &event.keystroke;
            if !stroke.modifiers.control
                && !stroke.modifiers.alt
                && !stroke.modifiers.platform
                && let Some(text) = &stroke.key_char
                && text.chars().count() == 1
                && text.chars().all(|ch| !ch.is_whitespace())
            {
                key(&text.to_lowercase(), w, cx);
            }
        })
        .child(surface(
            state,
            &view.menu,
            view.selected,
            false,
            at,
            gpui::size(width, main_height),
            window,
            cx,
        ))
        .children(child);
    deferred(shell).with_priority(3).into_any_element()
}

fn height(menu: &Menu, available: Pixels) -> Pixels {
    (ROW_HEIGHT * menu.items.len().max(1) as f32).min(available)
}

#[allow(clippy::too_many_arguments)]
fn surface(
    state: &Rc<RefCell<OpenMenu>>,
    menu: &Menu,
    selected: Option<usize>,
    submenu: bool,
    at: Point<Pixels>,
    size: gpui::Size<Pixels>,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = cx.theme().colors();
    let (scroll, expanded, focus) = {
        let view = state.borrow();
        (
            if submenu {
                view.sub_scroll.clone()
            } else {
                view.scroll.clone()
            },
            view.sub.map(|(parent, _)| parent),
            if submenu {
                view.sub_focus.clone()
            } else {
                view.focus.clone()
            },
        )
    };
    // A new scroll handle has no viewport yet when GPUI consumes scroll_to_item.
    if scroll.bounds().size.height == Pixels::ZERO
        && let Some(index) = selected
    {
        let row_bottom = ROW_HEIGHT * (index + 1) as f32;
        let offset = (row_bottom - size.height.max(ROW_HEIGHT)).max(Pixels::ZERO);
        scroll.set_offset(point(Pixels::ZERO, -offset));
    }
    let surface_id = if submenu {
        "menu-submenu"
    } else {
        "menu-surface"
    };
    let entries: Vec<_> = menu
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| item_node(item, !submenu && expanded == Some(i), window, cx))
        .collect();
    let main = state.clone();
    let submenu_hover = state.clone();
    let scale = window.scale_factor();
    let row_ids = Rc::new(RefCell::new(Vec::new()));
    let accessibility_rows = row_ids.clone();
    let row_scroll = scroll.clone();
    let row_menu = Rc::downgrade(state);
    let actions = canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            for (index, id) in row_ids.borrow_mut().drain(..) {
                let row_menu = row_menu.clone();
                window.on_a11y_action(id, gpui::accesskit::Action::Click, move |_, window, cx| {
                    if let (Some(state), Some(current)) = (row_menu.upgrade(), active(window, cx))
                        && Rc::ptr_eq(&state, &current)
                    {
                        activate(&state, index, submenu, window, cx);
                    }
                });
            }
        },
    )
    .absolute();
    let child = div()
        .id(surface_id)
        .debug_selector(move || surface_id.into())
        .absolute()
        .w(size.width)
        .h(size.height)
        .rounded_md()
        .bg(colors.elevated_surface_background)
        .shadow_md()
        .occlude()
        .role(Role::Menu)
        .track_focus(&focus)
        .a11y_synthetic_children(move |tree| {
            let surface = row_scroll.bounds();
            let offset = row_scroll.offset().y;
            let to_screen = |pixels: Pixels| f64::from(pixels.as_f32() * scale);
            for (index, node) in entries.iter().enumerate() {
                let id = tree.synthetic_node_id(index);
                let mut node = node.clone();
                if let Some(row) = row_scroll.bounds_for_item(index) {
                    let top = (row.top() + offset).max(surface.top());
                    let bottom = (row.bottom() + offset).min(surface.bottom());
                    if top < bottom {
                        node.set_bounds(gpui::accesskit::Rect::new(
                            to_screen(surface.left()),
                            to_screen(top),
                            to_screen(surface.right()),
                            to_screen(bottom),
                        ));
                    }
                }
                if node.supports_action(gpui::accesskit::Action::Click) {
                    accessibility_rows.borrow_mut().push((index, id));
                }
                tree.push_child(id, node);
                if selected == Some(index) {
                    tree.parent_node().set_active_descendant(id);
                }
            }
        })
        .when(!submenu, |div| {
            div.on_mouse_down_out(move |event, window, cx| {
                let view = main.borrow();
                if (view.sub.is_some() && view.sub_scroll.bounds().contains(&event.position))
                    || (event.button == MouseButton::Left
                        && view.trigger.is_some()
                        && view.anchor.contains(&event.position))
                {
                    return;
                }
                if window_overlay_has_child("popover", window, cx)
                    && popover_contains_point(event.position, window, cx)
                    && let Some(origin) = window_overlay_origin(window, cx)
                {
                    focus_window_overlay_origin(Some(&origin), window, cx);
                }
                drop(view);
                close_top_window_overlay(window, cx, "outside");
            })
        })
        .when(submenu, |surface| {
            surface.on_hover(move |entered, window, _| {
                if *entered {
                    let mut menu = submenu_hover.borrow_mut();
                    menu.hover += 1;
                    if let Some((parent, _)) = menu.sub {
                        menu.selected = Some(parent);
                        window.refresh();
                    }
                }
            })
        })
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .children(menu.items.iter().enumerate().map(|(index, item)| {
            let click = state.clone();
            let hover = state.clone();
            let expandable = matches!(item.kind, ItemKind::Submenu(_)) && !submenu;
            let icon = item.icon.clone();
            let keys = shortcut(item, window, cx);
            let mark = match item.kind {
                ItemKind::Check(true, _) => "✓",
                ItemKind::Submenu(_) => "›",
                _ => "",
            };
            let row = div()
                .id(index)
                .debug_selector(move || format!("menu-row-{index}"))
                .h(ROW_HEIGHT)
                .flex_shrink_0()
                .w_full()
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .when(selected == Some(index), |row| {
                    row.bg(colors.element_selected)
                })
                .when(item.disabled, |row| row.text_color(colors.text_disabled))
                .when(item.selectable(), |row| {
                    row.on_click(move |_, w, cx| activate(&click, index, submenu, w, cx))
                        .on_hover(move |over, w, cx| {
                            if !over {
                                return;
                            }
                            let mut view = hover.borrow_mut();
                            if submenu {
                                view.hover += 1;
                                if let Some((_, selected)) = view.sub.as_mut() {
                                    *selected = Some(index);
                                }
                            } else {
                                view.selected = Some(index);
                                view.hover += 1;
                                let generation = view.hover;
                                if expandable || view.sub.is_some() {
                                    let state = Rc::downgrade(&hover);
                                    w.spawn(cx, async move |cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(150))
                                            .await;
                                        cx.update(|w, cx| {
                                            if let Some(state) = state.upgrade()
                                                && active(w, cx)
                                                    .is_some_and(|menu| Rc::ptr_eq(&menu, &state))
                                            {
                                                let mut state = state.borrow_mut();
                                                if state.hover == generation
                                                    && state.selected == Some(index)
                                                {
                                                    if expandable {
                                                        open_sub(&mut state, index, w, cx);
                                                    } else {
                                                        close_sub(&mut state, false, w, cx);
                                                    }
                                                    w.refresh();
                                                }
                                            }
                                        })
                                        .ok();
                                    })
                                    .detach();
                                }
                            }
                            tracing::trace!("hovered menu row");
                            w.refresh();
                        })
                });
            if matches!(item.kind, ItemKind::Separator) {
                row.child(div().w_full().h(px(1.)).bg(colors.border))
            } else {
                row.children(icon.map(|icon| Icon::new(icon).size(IconSize::Small)))
                    .child(div().flex_1().overflow_hidden().child(item.label.clone()))
                    .children(keys)
                    .child(mark)
            }
        }))
        .child(actions);
    WindowPlacement::new(child, move |_, _| at)
}

/// Add a context menu to a GPUI container.
pub trait ContextMenuExt: Sized {
    fn context_menu(self, build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Self;
}

impl<T: StatefulInteractiveElement + ParentElement + Styled> ContextMenuExt for T {
    fn context_menu(self, build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Self {
        attach_context_menu(self, true, move |_, window, cx| {
            Some((build(Menu::new("context-menu"), window, cx), None))
        })
    }
}

// Padding supplies a pointer target while the editor owns the keyboard and accessibility actions.
pub(super) fn attach_context_menu<T: StatefulInteractiveElement + ParentElement + Styled>(
    element: T,
    full_target: bool,
    build: impl Fn(Option<Point<Pixels>>, &mut Window, &mut App) -> Option<ContextMenuContent> + 'static,
) -> T {
    let builder = Rc::new(build);
    let pointer = builder.clone();
    let open = move |position: Point<Pixels>, window: &mut Window, cx: &mut App| {
        if let Some((menu, _)) = pointer(Some(position), window, cx) {
            menu.open_at(
                window,
                cx,
                Bounds {
                    origin: position,
                    size: Default::default(),
                },
                "pointer",
                None,
            );
            cx.stop_propagation();
        }
    };
    let element = element
        .on_mouse_down(MouseButton::Right, {
            let open = open.clone();
            move |event, w, cx| {
                open(event.position, w, cx);
            }
        })
        .on_mouse_down(MouseButton::Left, move |event, w, cx| {
            if cfg!(target_os = "macos") && event.modifiers.control {
                w.prevent_default();
                open(event.position, w, cx);
            }
        });
    if !full_target {
        return element;
    }
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let anchor = bounds.clone();
    let open = move |via, w: &mut Window, cx: &mut App| {
        if let Some((menu, caret)) = builder(None, w, cx) {
            menu.open_at(w, cx, caret.unwrap_or_else(|| anchor.get()), via, None);
            cx.stop_propagation();
        }
    };
    let keyboard = open.clone();
    let accessible = open.clone();
    element
        .child(bounds_probe(bounds))
        .on_action(move |_: &OpenContextMenu, w, cx| keyboard("keyboard", w, cx))
        .on_action(move |_: &AccessibleContextMenu, w, cx| accessible("accessibility", w, cx))
        .on_a11y_action(gpui::accesskit::Action::ShowContextMenu, move |_, w, cx| {
            open("accessibility", w, cx);
        })
}

gpui::actions!(yard_context_menu, [AccessibleContextMenu]);

#[doc(hidden)]
pub fn show_context_menu_for_element(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    focus.dispatch_action(&AccessibleContextMenu, window, cx);
}

type BuildMenu = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

#[derive(IntoElement)]
pub struct MenuButton {
    id: ElementId,
    label: SharedString,
    build: Option<BuildMenu>,
}

impl MenuButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            build: None,
        }
    }
    pub fn menu(mut self, build: impl Fn(&mut Window, &mut App) -> Menu + 'static) -> Self {
        self.build = Some(Rc::new(build));
        self
    }
    #[doc(hidden)]
    pub fn a11y_node(&self, window: &Window, cx: &App) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(self.label.to_string());
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(
            active(window, cx)
                .is_some_and(|state| state.borrow().trigger.as_ref() == Some(&self.id)),
        );
        node
    }
}

impl RenderOnce for MenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let node = self.a11y_node(window, cx);
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let probe = bounds.clone();
        let own_focus = focus.clone();
        let id = self.id.clone();
        let action = move |w: &mut Window, cx: &mut App| {
            if active(w, cx).is_some_and(|state| state.borrow().trigger.as_ref() == Some(&id)) {
                close_top_window_overlay(w, cx, "toggle");
            } else if let Some(build) = &self.build {
                let origin = window_overlay_origin_for(&own_focus, w, cx);
                close_window_overlay(w, cx, "replaced");
                focus_window_overlay_origin(origin.as_ref(), w, cx);
                build(w, cx).open_at(w, cx, bounds.get(), "button", Some(id.clone()));
            }
            cx.stop_propagation();
        };
        div()
            .id(self.id)
            .relative()
            .flex_none()
            .self_start()
            .role(Role::Button)
            .aria_label(self.label.clone())
            .track_focus(&focus)
            .key_context("YardMenuButton")
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().colors().element_background)
            .a11y_synthetic_children(move |tree| {
                tree.parent_node().set_has_popup(HasPopup::Menu);
                tree.parent_node()
                    .set_expanded(node.is_expanded().unwrap_or(false));
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click({
                let action = action.clone();
                move |_, w, cx| action(w, cx)
            })
            .on_action({
                let action = action.clone();
                move |_: &OpenMenuButton, w, cx| action(w, cx)
            })
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, w, cx| {
                action(w, cx)
            })
            .child(self.label)
            .child(bounds_probe(probe))
            .when(
                focus.is_focused(window) && window.last_input_was_keyboard(),
                |button| button.child(crate::button::focus_ring(cx)),
            )
    }
}
