use super::popover::{PopupTrigger, popover_contains_point};
use crate::{
    Button, Icon, IconId, IconName, IconSize, Label, LabelSize, OverlayCloseReason, Space,
    TextColor, close_window_overlay, may_restore_overlay_focus,
    modal_layer::{
        OverlayFrame, WindowOverlay, active_menu, close_top_window_overlay,
        focus_window_overlay_origin, set_menu_overlay, set_menu_overlay_focus,
        window_overlay_contains_focus, window_overlay_has_child, window_overlay_origin_for,
    },
    raised_frame,
    theming::*,
    type_ahead::TypeAhead,
    window_overlay_origin,
};
use gpui::{
    Action, AnyElement, App, AppContext, Bounds, Context, DismissEvent, Display, Element,
    ElementId, Entity, EventEmitter, FocusHandle, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, Point, Position,
    Render, RenderOnce, ScrollHandle, SharedString, Size, StatefulInteractiveElement, Style,
    Styled, Subscription, Task, WeakEntity, Window,
    accesskit::{Action as A11yAction, HasPopup, Node, NodeId, Role, Toggled},
    canvas, deferred, div, point,
    prelude::FluentBuilder,
    px, rems,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ops::Range,
    rc::Rc,
    time::Duration,
};
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

/// Root menu node and row nodes reported by accessibility queries.
pub type MenuAccessibility = (NodeId, Node, Vec<(NodeId, Node)>);

type Activate = Rc<dyn Fn(&mut Window, &mut App)>;
type OnHighlight = Rc<dyn Fn(Option<usize>, &mut App)>;
type MenuBuilder = Rc<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;
type Rebuild = (Entity<OpenMenu>, MenuBuilder);
type RunItem = Box<dyn FnOnce(&mut Window, &mut App, &tracing::Span)>;
type ContextMenuContent = (Menu, Option<Bounds<Pixels>>);

/// The row that opened a menu and the rows its commands act on.
#[derive(Clone, Debug)]
pub struct RowMenu<Id> {
    pub row: Id,
    /// The selection when it holds the row, otherwise the row alone.
    pub rows: HashSet<Id>,
}

pub(super) type RowMenuBuilder<Id> = Rc<dyn Fn(Menu, &RowMenu<Id>, &mut Window, &mut App) -> Menu>;

impl<Id> RowMenu<Id> {
    pub(super) fn build(
        &self,
        menu: Menu,
        build: &RowMenuBuilder<Id>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Menu> {
        // An empty row menu still handles the request, even inside another menu target.
        cx.stop_propagation();
        // Keep the component's diagnostic ID even if the builder replaces the menu.
        let id = menu.id.clone();
        let mut menu = build(menu, self, window, cx);
        menu.id = id;
        menu.items
            .iter()
            .any(|item| !matches!(item.kind, ItemKind::Header | ItemKind::Separator))
            .then_some(menu)
    }
}

// A raw macOS Control-left down can still produce a primary click on mouse-up.
pub(super) fn control_click(event: &gpui::ClickEvent) -> bool {
    cfg!(target_os = "macos")
        && matches!(event, gpui::ClickEvent::Mouse(click) if click.down.modifiers.control)
}

pub(super) fn has_open_menu(window: &Window, cx: &App) -> bool {
    active(window, cx).is_some()
}

/// A case-insensitive letter and its byte range within the displayed menu label.
#[derive(Clone)]
pub struct MenuAccessKey {
    letter: String,
    range: Range<usize>,
}

impl MenuAccessKey {
    /// Removes mnemonic marks while preserving escaped ampersands.
    pub fn display_label(label: &str) -> SharedString {
        Self::parse(label).0.into()
    }

    /// Assigns the explicit letter, or the first letter unused by earlier siblings.
    pub fn assign(label: &str, used: &mut HashSet<String>) -> (SharedString, Option<Self>) {
        let (label, marked) = Self::parse(label);
        let key = marked.or_else(|| {
            label.char_indices().find_map(|(start, ch)| {
                let key = Self::new(start, ch);
                (ch.is_alphabetic() && !used.contains(&key.letter)).then_some(key)
            })
        });
        if let Some(key) = &key {
            used.insert(key.letter.clone());
        }
        (label.into(), key)
    }

    fn parse(label: &str) -> (String, Option<Self>) {
        let mut clean = String::with_capacity(label.len());
        let mut chars = label.chars().peekable();
        let mut marked = None;
        while let Some(ch) = chars.next() {
            match ch {
                '&' if chars.next_if_eq(&'&').is_some() => clean.push('&'),
                '&' if chars.peek().is_some_and(|ch| ch.is_alphabetic()) => {
                    if marked.is_none() {
                        marked = chars.peek().map(|ch| Self::new(clean.len(), *ch));
                    }
                }
                '\n' | '\r' => clean.push(' '),
                _ => clean.push(ch),
            }
        }
        (clean, marked)
    }

    fn new(start: usize, ch: char) -> Self {
        Self {
            letter: ch.to_lowercase().collect(),
            range: start..start + ch.len_utf8(),
        }
    }

    pub fn matches(&self, lowercase: &str) -> bool {
        self.letter == lowercase
    }

    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

type BarEdge = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type BarClose = Rc<dyn Fn(OverlayCloseReason, bool, &mut Window, &mut App) -> bool>;

/// Connects a menu to its title bar's focus and keyboard navigation.
pub struct MenuBarNavigation {
    pub origin: Option<FocusHandle>,
    pub on_edge: BarEdge,
    pub on_close: BarClose,
}

#[derive(Clone, Copy)]
pub(crate) struct MenuRows {
    pub(crate) entry: Pixels,
    header: Pixels,
    separator: Pixels,
}

impl MenuRows {
    pub(crate) fn new(window: &Window, cx: &App) -> Self {
        let step = |space: Space| space.px(window, cx);
        Self {
            entry: window.pixel_snap(step(Space::S20) + step(Space::S8)),
            header: window.pixel_snap(step(Space::S24) + step(Space::S4)),
            separator: window.pixel_snap(step(Space::S8)),
        }
    }

    fn height(self, item: &Item) -> Pixels {
        match item.kind {
            ItemKind::Header => self.header,
            ItemKind::Separator => self.separator,
            _ => self.entry,
        }
    }

    fn offset(self, preceding: &[Item]) -> Pixels {
        preceding.iter().map(|item| self.height(item)).sum()
    }

    fn surface_height(self, menu: &Menu, available: Pixels) -> Pixels {
        let content = if menu.items.is_empty() {
            self.entry
        } else {
            self.offset(&menu.items)
        };
        content.min(available)
    }
}

enum ItemKind {
    Entry(Activate),
    Action(Box<dyn Action>, Option<FocusHandle>, Option<Activate>),
    Check(bool, Activate),
    Header,
    Separator,
    Submenu(Menu),
}

struct Item {
    id: usize,
    label: SharedString,
    description: Option<SharedString>,
    access_key: Option<MenuAccessKey>,
    kind: ItemKind,
    disabled: bool,
    icon: Option<IconId>,
    checked: Option<bool>,
    shortcut_focus: Option<FocusHandle>,
}

impl Item {
    fn check_state(&self) -> Option<bool> {
        match self.kind {
            ItemKind::Check(checked, _) => Some(checked),
            _ => self.checked,
        }
    }

    fn selectable(&self) -> bool {
        !self.disabled && !matches!(self.kind, ItemKind::Header | ItemKind::Separator)
    }
}

/// How a menu was opened. Supplies the log word, initial selection, and anchor rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOpen {
    Pointer,
    Keyboard,
    ButtonPointer,
    ButtonKeyboard,
    Accessibility,
    Extension,
    Dropdown,
    Hover,
    AccessKey,
}

impl MenuOpen {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
            Self::ButtonPointer | Self::ButtonKeyboard => "button",
            Self::Accessibility => "accessibility",
            Self::Extension => "extension",
            Self::Dropdown => "dropdown",
            Self::Hover => "hover",
            Self::AccessKey => "access-key",
        }
    }

    fn selects_first(self) -> bool {
        !matches!(self, Self::Pointer | Self::ButtonPointer | Self::Hover)
    }

    fn element_anchor(self) -> bool {
        matches!(
            self,
            Self::Dropdown | Self::Keyboard | Self::Accessibility | Self::AccessKey
        )
    }

    pub(crate) fn from_click(event: &gpui::ClickEvent) -> Self {
        match event {
            gpui::ClickEvent::Mouse(_) | gpui::ClickEvent::Touch(_) => Self::ButtonPointer,
            gpui::ClickEvent::Keyboard(_) => Self::ButtonKeyboard,
        }
    }
}

/// A menu drawn in the window's overlay.
pub struct Menu {
    id: ElementId,
    from_bar: bool,
    bar_navigation: Option<Box<MenuBarNavigation>>,
    expand_first_submenu: bool,
    initial_submenu: Option<usize>,
    items: Vec<Item>,
    next_id: usize,
    builder: Option<MenuBuilder>,
    first_row_update: Option<Box<Task<Menu>>>,
    pub(super) text_origin: Option<FocusHandle>,
    dropdown: Option<DropdownMenu>,
}

pub(crate) type TriggerAnchor = Cell<Option<Bounds<Pixels>>>;

pub(crate) fn use_trigger_anchor(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
    on_release: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Entity<TriggerAnchor> {
    window.use_keyed_state((id.clone(), "bounds"), cx, move |window, cx| {
        let handle = window.window_handle();
        cx.on_release(move |_: &mut TriggerAnchor, cx| {
            cx.defer(move |cx| {
                // The window may already be closed when the deferred release runs.
                handle
                    .update(cx, |_, window, cx| on_release(window, cx))
                    .ok();
            });
        })
        .detach();
        Cell::new(None)
    })
}

pub(crate) fn update_trigger_anchor(
    anchor: &gpui::Entity<TriggerAnchor>,
    bounds: Option<Bounds<Pixels>>,
    expanded: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let previous = anchor.read(cx).replace(bounds);
    if expanded && bounds != previous {
        // The overlay was built before layout published the new anchor.
        window.defer(cx, |window, _| window.refresh());
    }
}

struct DropdownMenu {
    trigger: FocusHandle,
    anchor: WeakEntity<TriggerAnchor>,
    _dismiss: Vec<Subscription>,
    on_highlight: Option<OnHighlight>,
}

impl Menu {
    /// A menu whose check rows leave it open and whose rows are built again after each choice.
    ///
    /// Entries, actions, and submenus behave as in [`Menu::new`]. When rebuilt, a row is
    /// recognised as the same row by its label (first unused match, in order) and keeps its id
    /// for selection, screen reader focus, and pending clicks; an open submenu follows its parent
    /// row the same way.
    pub fn persistent(
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut App,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Menu {
        let builder: MenuBuilder = Rc::new(build);
        let mut menu = builder(Menu::new(id), window, cx);
        menu.builder = Some(builder);
        menu
    }

    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            from_bar: false,
            bar_navigation: None,
            expand_first_submenu: false,
            initial_submenu: None,
            items: Vec::new(),
            next_id: 0,
            builder: None,
            first_row_update: None,
            text_origin: None,
            dropdown: None,
        }
    }

    fn push(mut self, label: impl Into<SharedString>, kind: ItemKind, disabled: bool) -> Self {
        let label = label.into();
        let label = if label.contains(['\r', '\n']) {
            label.replace(['\r', '\n'], " ").into()
        } else {
            label
        };
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Item {
            id,
            label,
            access_key: None,
            kind,
            disabled,
            icon: None,
            checked: None,
            description: None,
            shortcut_focus: None,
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

    /// Replaces the disabled first row once the entries have loaded.
    pub(super) fn update_first_row(mut self, rows: Task<Menu>) -> Self {
        debug_assert!(self.items.first().is_some_and(|item| item.disabled));
        self.first_row_update = Some(Box::new(rows));
        self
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
        self.push(label, ItemKind::Action(action, focus, None), disabled)
    }

    /// Adds an action row whose caller supplies availability and rechecks it on
    /// activation. Its shortcut is still resolved from the live keymap.
    pub fn guarded_action(
        self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        focus: FocusHandle,
        disabled: bool,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.push(
            label,
            ItemKind::Action(action, Some(focus), Some(Rc::new(run))),
            disabled,
        )
    }

    pub fn check(
        self,
        label: impl Into<SharedString>,
        checked: bool,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.push(label, ItemKind::Check(checked, Rc::new(run)), false)
    }

    /// Marks the preceding action as a checkable command.
    pub fn checked(mut self, checked: bool) -> Self {
        if let Some(item) = self.items.last_mut()
            && matches!(item.kind, ItemKind::Action(..))
        {
            item.checked = Some(checked);
        }
        self
    }

    /// Sets the accessible description of the last item.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        if let Some(item) = self.items.last_mut() {
            item.description = Some(description.into());
        }
        self
    }

    pub fn header(self, label: impl Into<SharedString>) -> Self {
        self.push(label, ItemKind::Header, false)
    }

    pub fn separator(self) -> Self {
        self.push("", ItemKind::Separator, false)
    }

    pub fn submenu(self, label: impl Into<SharedString>, build: impl FnOnce(Menu) -> Menu) -> Self {
        let mut menu = build(Self::new("submenu"));
        let before = menu.items.len();
        menu.items
            .retain(|item| !matches!(item.kind, ItemKind::Submenu(_)));
        let removed = before - menu.items.len();
        if removed > 0 {
            tracing::error!(id = %self.id, removed, "submenu inside submenu omitted");
            log::error!("submenu inside submenu omitted in menu {}", self.id);
        }
        self.push(label, ItemKind::Submenu(menu), false)
    }

    /// Expands the first enabled submenu when this menu opens.
    pub fn expand_first_submenu(mut self) -> Self {
        self.expand_first_submenu = true;
        self
    }

    /// Expands the submenu at this row when the menu opens.
    pub fn expand_submenu(mut self, index: usize) -> Self {
        self.initial_submenu = Some(index);
        self
    }

    /// Resolves ampersand marks and assigns access keys recursively.
    pub fn with_access_keys(mut self) -> Self {
        self.assign_access_keys();
        self
    }

    fn assign_access_keys(&mut self) {
        let mut used = HashSet::new();
        for item in &mut self.items {
            match &mut item.kind {
                ItemKind::Separator => continue,
                ItemKind::Header => {
                    item.label = MenuAccessKey::display_label(&item.label);
                    continue;
                }
                ItemKind::Submenu(menu) => menu.assign_access_keys(),
                _ => {}
            }
            (item.label, item.access_key) = MenuAccessKey::assign(&item.label, &mut used);
        }
    }

    /// Attaches title-bar focus and keyboard navigation callbacks to this menu.
    pub fn with_bar_navigation(mut self, navigation: MenuBarNavigation) -> Self {
        self.bar_navigation = Some(Box::new(navigation));
        self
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
            MenuOpen::Extension,
            None,
            None,
        );
    }

    /// Opens a title-bar menu at its button and replaces the window overlay.
    pub fn open_from_bar(
        mut self,
        window: &mut Window,
        cx: &mut App,
        anchor: Bounds<Pixels>,
        via: MenuOpen,
    ) {
        self.from_bar = true;
        let trigger = self.id.clone();
        self.open_at(window, cx, anchor, via, Some(trigger), None);
    }

    /// Returns the element id of the currently open title-bar menu, if any.
    pub fn open_bar_id(window: &Window, cx: &App) -> Option<ElementId> {
        let state = active(window, cx)?;
        let state = state.read(cx);
        state.menu.from_bar.then(|| state.menu.id.clone())
    }

    pub(crate) fn open_dropdown(
        mut self,
        trigger: &FocusHandle,
        anchor: &gpui::Entity<TriggerAnchor>,
        dismiss: Vec<Subscription>,
        on_highlight: Option<OnHighlight>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(bounds) = anchor.read(cx).get() else {
            return;
        };
        self.dropdown = Some(DropdownMenu {
            trigger: trigger.clone(),
            anchor: anchor.downgrade(),
            _dismiss: dismiss,
            on_highlight,
        });
        let id = self.id.clone();
        self.open_at(window, cx, bounds, MenuOpen::Dropdown, Some(id), None);
    }

    pub(crate) fn dropdown_is_open(trigger: &FocusHandle, window: &Window, cx: &App) -> bool {
        dropdown_state(trigger, window, cx).is_some()
    }

    pub(crate) fn dismiss_dropdown(
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
        reason: OverlayCloseReason,
    ) -> bool {
        if Self::dropdown_is_open(trigger, window, cx) {
            close_top_window_overlay(window, cx, reason);
            true
        } else {
            false
        }
    }

    pub(crate) fn dismiss_unmounted_dropdown(
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        let unmounted = dropdown_state(trigger, window, cx).is_some_and(|state| {
            state
                .read(cx)
                .menu
                .dropdown
                .as_ref()
                .is_some_and(|menu| menu.anchor.upgrade().is_none())
        });
        if unmounted {
            close_top_window_overlay(window, cx, OverlayCloseReason::TriggerRemoved);
        }
    }

    pub(crate) fn render_dropdown(
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        // A standalone GPUI host can use a dropdown without installing a shell overlay.
        if crate::modal_layer::window_overlay_root(window, cx).is_some() {
            return None;
        }
        Self::dropdown_is_open(trigger, window, cx)
            .then(|| crate::modal_layer::render_window_overlay(window, cx))
    }

    fn resolve_actions(&mut self, origin: Option<&FocusHandle>, window: &Window, cx: &mut App) {
        for item in &mut self.items {
            match &mut item.kind {
                ItemKind::Action(action, focus, run) => {
                    item.shortcut_focus = focus.as_ref().or(origin).cloned();
                    if run.is_some() {
                        continue;
                    }
                    let available_here = item.shortcut_focus.as_ref().map_or_else(
                        || window.is_action_available(action.as_ref(), cx),
                        |focus| window.is_action_available_in(action.as_ref(), focus, cx),
                    );
                    item.disabled |=
                        !available_here && !has_global_action(action.as_ref(), window, cx);
                }
                ItemKind::Submenu(menu) => menu.resolve_actions(origin, window, cx),
                _ => {}
            }
        }
    }

    pub(super) fn open_at(
        mut self,
        window: &mut Window,
        cx: &mut App,
        anchor: Bounds<Pixels>,
        via: MenuOpen,
        trigger: Option<ElementId>,
        before_button: Option<FocusHandle>,
    ) {
        let _group = tracing::info_span!("menu-open", id = %self.id, via = via.as_str()).entered();
        let from_bar = self.from_bar;
        let dropdown_trigger = self.dropdown.as_ref().map(|menu| menu.trigger.clone());
        let dropdown = dropdown_trigger.is_some();
        // Menu buttons retain their overlay replacement behavior.
        let parent_focus = self.text_origin.as_ref().or(dropdown_trigger.as_ref());
        let in_popover = (trigger.is_none() || dropdown)
            && parent_focus.map_or_else(
                || popover_contains_point(anchor.origin, window, cx),
                |origin| window_overlay_contains_focus("popover", origin, window, cx),
            );
        let previous = if in_popover {
            if window_overlay_has_child("popover", window, cx) {
                close_top_window_overlay(window, cx, OverlayCloseReason::Replaced);
            }
            self.text_origin.clone().or_else(|| window.focused(cx))
        } else {
            let reason = if from_bar && Self::open_bar_id(window, cx).is_some() {
                OverlayCloseReason::MenuBarSwitch
            } else {
                OverlayCloseReason::Replaced
            };
            close_window_overlay(window, cx, reason);
            self.bar_navigation.as_ref().map_or_else(
                || window_overlay_origin(window, cx),
                |bar| bar.origin.clone(),
            )
        };
        self.resolve_actions(previous.as_ref(), window, cx);
        let focus = cx.focus_handle();
        let selected = self
            .dropdown
            .as_ref()
            .and_then(|_| {
                self.items
                    .iter()
                    .position(|item| item.check_state() == Some(true) && item.selectable())
            })
            .or_else(|| {
                via.selects_first()
                    .then(|| self.items.iter().position(Item::selectable))
                    .flatten()
            });
        let submenu = |item: &Item| item.selectable() && matches!(item.kind, ItemKind::Submenu(_));
        let initial_submenu = self
            .initial_submenu
            .filter(|&index| self.items.get(index).is_some_and(submenu))
            .or_else(|| {
                self.expand_first_submenu
                    .then(|| self.items.iter().position(submenu))
                    .flatten()
            });
        let on_bar_close = self.bar_navigation.as_ref().map(|bar| bar.on_close.clone());
        let first_row_update = self.first_row_update.take();
        // Keep the activation observer in its own entity so its callback can close
        // the menu synchronously without re-entering OpenMenu.
        let activation = cx.new(|cx: &mut Context<Subscription>| {
            cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    close_top_window_overlay(window, cx, OverlayCloseReason::WindowInactive);
                }
            })
        });
        let on_highlight = self
            .dropdown
            .as_ref()
            .and_then(|dropdown| dropdown.on_highlight.clone());
        let entity = cx.new(|cx: &mut Context<OpenMenu>| {
            if let Some(cb) = on_highlight.clone() {
                cx.on_release(move |_: &mut OpenMenu, cx| {
                    cb(None, cx);
                })
                .detach();
            }
            OpenMenu {
                anchor,
                element_anchor: via.element_anchor(),
                pending_focus: dropdown,
                activation: Some(activation),
                trigger,
                ..OpenMenu::new(self, focus.clone(), selected)
            }
        });
        let opening = entity.downgrade();
        if let Some(rows) = first_row_update {
            let pending = opening.clone();
            let task = window.spawn(cx, async move |cx| {
                let rows = (*rows).await;
                cx.update(|window, cx| {
                    if let Some(state) = pending.upgrade()
                        && active(window, cx).is_some_and(|current| current == state)
                    {
                        state.update(cx, |menu, cx| menu.replace_first_row(rows, window, cx));
                    }
                })
                .ok();
            });
            entity.update(cx, |menu, _| menu.first_row_task = Some(task));
        }
        let closing_menu = opening.clone();
        let draw_menu = opening.clone();
        let closing_focus = focus.clone();
        let closing_trigger = dropdown_trigger.clone();
        let overlay = WindowOverlay {
            owner: "menu",
            pending: false,
            origin: previous.clone(),
            focus: vec![focus.clone()],
            render: Some(OverlayFrame {
                draw: Some(Rc::new(move |_, _| {
                    draw_menu.upgrade().map_or_else(
                        || div().absolute().into_any_element(),
                        IntoElement::into_any_element,
                    )
                })),
                on_loss: menu_focus_lost,
            }),
            close: Rc::new(move |window, cx, reason| {
                tracing::debug!(reason = reason.as_str(), "closed menu");
                if from_bar && on_bar_close.is_none() && reason != OverlayCloseReason::MenuBarSwitch
                {
                    tracing::debug!(reason = reason.as_str(), "left application menu bar");
                }
                let mut handles = closing_menu.upgrade().map_or_else(
                    || vec![closing_focus.clone()],
                    |menu| menu.read(cx).focus_handles(cx),
                );
                handles.extend(closing_trigger.clone());
                let may_restore = may_restore_overlay_focus(handles.iter(), window, cx);
                let handled = on_bar_close
                    .as_ref()
                    .is_some_and(|close| close(reason, may_restore, window, cx));
                if !handled
                    && (reason.restores_focus()
                        || (dropdown && reason == OverlayCloseReason::Outside))
                    && may_restore
                {
                    // Escape returns to the button. Leaving the application restores the
                    // control that had focus before the button took it.
                    let previous = if reason == OverlayCloseReason::WindowInactive {
                        before_button.as_ref().or(previous.as_ref())
                    } else {
                        previous.as_ref()
                    };
                    focus_window_overlay_origin(previous, window, cx);
                }
            }),
        };
        set_menu_overlay(
            window,
            cx,
            overlay,
            entity.clone(),
            in_popover.then_some("popover"),
        );

        if let Some(cb) = on_highlight
            && selected.is_some()
        {
            cb(selected, cx);
        }

        if let Some(trigger) = dropdown_trigger {
            // Keep the trigger in the dispatch path until the deferred menu mounts.
            trigger.focus(window, cx);
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    if let Some(state) = opening.upgrade()
                        && active(window, cx).is_some_and(|current| current == state)
                    {
                        let refresh = state.update(cx, |menu, cx| {
                            menu.pending_focus = false;
                            if trigger.is_focused(window) && menu.focus.is_rendered(window) {
                                menu.focus.focus(window, cx);
                                false
                            } else {
                                true
                            }
                        });
                        if refresh {
                            window.refresh();
                        }
                    }
                });
            });
        } else if let Some(index) = initial_submenu {
            entity.update(cx, |menu, cx| menu.open_sub(index, window, cx));
        } else {
            focus.focus(window, cx);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn a11y_nodes(window: &Window, cx: &App) -> Option<MenuAccessibility> {
        let state = active(window, cx)?;
        let state = state.read(cx);
        Some(menu_nodes(
            &state.menu,
            state.selected,
            state.submenu.as_ref().map(|sub| sub.row),
            &state.scroll,
            window,
            cx,
        ))
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn submenu_a11y_nodes(window: &Window, cx: &App) -> Option<MenuAccessibility> {
        let state = active(window, cx)?;
        let sub = state.read(cx).submenu.as_ref()?.entity.read(cx);
        Some(menu_nodes(
            &sub.menu,
            sub.selected,
            None,
            &sub.scroll,
            window,
            cx,
        ))
    }
}

fn has_global_action(action: &dyn Action, window: &Window, cx: &mut App) -> bool {
    // GPUI's App query checks the active window before the global listeners.
    // While a window is being updated it is unavailable to that query.
    #[allow(
        clippy::disallowed_methods,
        reason = "application menu checks GPUI's active window for global action availability"
    )]
    if let Some(active) = cx.active_window()
        && active != window.window_handle()
        && let Ok(available) = active.update(cx, |_, _, cx| cx.is_action_available(action))
    {
        return available;
    }
    cx.is_action_available(action)
}

#[cfg(any(test, feature = "test-support"))]
fn menu_nodes(
    menu: &Menu,
    selected: Option<usize>,
    expanded: Option<usize>,
    scroll: &ScrollHandle,
    window: &Window,
    cx: &App,
) -> MenuAccessibility {
    let mut root = Node::new(Role::Menu);
    let rows: Vec<_> = menu
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mut node = item_node(item, expanded == Some(index), window, cx);
            set_row_a11y_bounds(&mut node, scroll, index, window.scale_factor());
            (NodeId(item.id as u64 + 2), node)
        })
        .collect();
    root.set_children(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    if let Some(index) = selected {
        root.set_active_descendant(rows[index].0);
    }
    (NodeId(1), root, rows)
}

fn set_row_a11y_bounds(node: &mut Node, scroll: &ScrollHandle, index: usize, scale: f32) {
    let Some(row) = scroll.bounds_for_item(index) else {
        return;
    };
    let frame = scroll.bounds();
    let offset = scroll.offset().y;
    let top = (row.top() + offset).max(frame.top());
    let bottom = (row.bottom() + offset).min(frame.bottom());
    let to_screen = |value: Pixels| f64::from(value.as_f32() * scale);
    if top < bottom {
        node.set_bounds(gpui::accesskit::Rect::new(
            to_screen(row.left()),
            to_screen(top),
            to_screen(row.right()),
            to_screen(bottom),
        ));
    }
}

struct OpenSubmenu {
    row: usize,
    entity: Entity<OpenMenu>,
    _subscription: Subscription,
}

pub(crate) struct OpenMenu {
    menu: Menu,
    anchor: Bounds<Pixels>,
    element_anchor: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    selected: Option<usize>,
    pending_focus: bool,
    type_ahead: TypeAhead,
    hover_task: Option<Task<()>>,
    first_row_task: Option<Task<()>>,
    activation: Option<Entity<Subscription>>,
    trigger: Option<ElementId>,
    parent: Option<WeakEntity<OpenMenu>>,
    submenu: Option<OpenSubmenu>,
}

impl EventEmitter<DismissEvent> for OpenMenu {}

pub(super) fn focused_text_menu(
    origin: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Option<Vec<FocusHandle>> {
    let menu = active(window, cx)?;
    let state = menu.read(cx);
    let handles = state.focus_handles(cx);
    if state.menu.text_origin.as_ref() == Some(origin)
        && handles
            .iter()
            .any(|focus| focus.contains_focused(window, cx))
    {
        Some(handles)
    } else {
        None
    }
}

pub(super) fn menu_contains_point(position: Point<Pixels>, window: &Window, cx: &App) -> bool {
    crate::text_input::completion::contains_point(position, window, cx)
        || active(window, cx).is_some_and(|state| {
            let state = state.read(cx);
            state.scroll.bounds().contains(&position)
                || state
                    .submenu
                    .as_ref()
                    .is_some_and(|sub| sub.entity.read(cx).scroll.bounds().contains(&position))
        })
}

fn active(window: &Window, cx: &App) -> Option<Entity<OpenMenu>> {
    active_menu(window, cx)
}

fn is_active_menu(menu: &Entity<OpenMenu>, window: &Window, cx: &App) -> bool {
    let Some(root) = active(window, cx) else {
        return false;
    };
    &root == menu
        || root
            .read(cx)
            .submenu
            .as_ref()
            .is_some_and(|sub| &sub.entity == menu)
}

fn menu_focus_lost(reason: OverlayCloseReason, window: &mut Window, cx: &mut App) {
    if reason == OverlayCloseReason::FocusOut
        && let Some(state) = active(window, cx)
    {
        let close_sub = {
            let menu = state.read(cx);
            if menu.pending_focus {
                return;
            }
            menu.submenu.as_ref().is_some_and(|sub| {
                let child_focus = &sub.entity.read(cx).focus;
                !child_focus.is_rendered(window)
                    && may_restore_overlay_focus([&menu.focus, child_focus], window, cx)
            })
        };
        if close_sub {
            state.update(cx, |menu, cx| menu.close_sub(true, window, cx));
            return;
        }
    }
    close_top_window_overlay(window, cx, reason);
}

fn dropdown_state(trigger: &FocusHandle, window: &Window, cx: &App) -> Option<Entity<OpenMenu>> {
    active(window, cx).filter(|state| {
        state
            .read(cx)
            .menu
            .dropdown
            .as_ref()
            .is_some_and(|menu| &menu.trigger == trigger)
    })
}

fn shortcut(item: &Item, window: &Window, cx: &App) -> Option<String> {
    let ItemKind::Action(action, ..) = &item.kind else {
        return None;
    };
    let binding = match &item.shortcut_focus {
        Some(focus) => window.highest_precedence_binding_for_action_in(action.as_ref(), focus),
        None => window.highest_precedence_binding_for_action(action.as_ref()),
    }?;
    Some(binding_shortcut_text(&binding, cx))
}

pub(crate) fn binding_shortcut_text(binding: &gpui::KeyBinding, cx: &App) -> String {
    shortcut_text(binding.keystrokes(), cx, gpui::KeybindingKeystroke::display)
}

/// Formats the keys pressed so far using the same platform labels as menu shortcuts.
pub fn text_for_keystrokes(keys: &[gpui::Keystroke], cx: &App) -> String {
    shortcut_text(keys, cx, gpui::Keystroke::display)
}

fn shortcut_text<K>(
    keys: &[K],
    cx: &App,
    display: fn(&K, gpui::OperatingSystem) -> gpui::KeystrokeDisplay<'_>,
) -> String {
    let os = cx.platform_info().os;
    keys.iter()
        .map(|key| display(key, os).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

fn item_node(item: &Item, expanded: bool, window: &Window, cx: &App) -> Node {
    let mut node = Node::new(match item.kind {
        ItemKind::Check(..) => Role::MenuItemCheckBox,
        ItemKind::Action(..) if item.checked.is_some() => Role::MenuItemCheckBox,
        ItemKind::Header => Role::Heading,
        ItemKind::Separator => Role::Splitter,
        _ => Role::MenuItem,
    });
    if !item.label.is_empty() {
        node.set_label(item.label.to_string());
    }
    if let Some(description) = &item.description {
        node.set_description(description.to_string());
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
    if let Some(checked) = item.check_state() {
        node.set_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    if matches!(item.kind, ItemKind::Submenu(_)) {
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(expanded);
        if item.selectable() {
            node.add_action(A11yAction::Expand);
            node.add_action(A11yAction::Collapse);
        }
    }
    node
}

enum KeyOutcome {
    None,
    Close(OverlayCloseReason),
    Activate(usize),
    Edge(BarEdge, bool),
}

impl OpenMenu {
    fn new(menu: Menu, focus: FocusHandle, selected: Option<usize>) -> Self {
        Self {
            menu,
            anchor: Bounds::default(),
            element_anchor: false,
            focus,
            scroll: ScrollHandle::new(),
            selected,
            pending_focus: false,
            type_ahead: TypeAhead::default(),
            hover_task: None,
            first_row_task: None,
            activation: None,
            trigger: None,
            parent: None,
            submenu: None,
        }
    }

    pub(crate) fn cancel_pending(&mut self) {
        self.hover_task = None;
        self.first_row_task = None;
        self.activation = None;
        self.submenu = None;
    }

    fn focus_handles(&self, cx: &App) -> Vec<FocusHandle> {
        let mut handles = vec![self.focus.clone()];
        if let Some(sub) = &self.submenu {
            handles.push(sub.entity.read(cx).focus.clone());
        }
        handles
    }

    fn root_id(&self, cx: &App) -> ElementId {
        self.parent
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .map_or_else(
                || self.menu.id.clone(),
                |parent| parent.read(cx).root_id(cx),
            )
    }

    fn bar_on_edge(&self, cx: &App) -> Option<BarEdge> {
        self.parent
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .and_then(|parent| parent.read(cx).bar_on_edge(cx))
            .or_else(|| {
                self.menu
                    .bar_navigation
                    .as_ref()
                    .map(|bar| bar.on_edge.clone())
            })
    }

    fn anchor(&self, cx: &App) -> Bounds<Pixels> {
        self.menu
            .dropdown
            .as_ref()
            .and_then(|dropdown| dropdown.anchor.upgrade())
            .and_then(|anchor| anchor.read(cx).get())
            .unwrap_or(self.anchor)
    }

    fn open_sub(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sub) = &self.submenu
            && sub.row == index
        {
            let focus = sub.entity.read(cx).focus.clone();
            focus.focus(window, cx);
            return;
        }
        if !matches!(
            self.menu.items.get(index).map(|item| &item.kind),
            Some(ItemKind::Submenu(_))
        ) {
            return;
        }
        self.close_sub(false, window, cx);
        let Some(ItemKind::Submenu(slot)) =
            self.menu.items.get_mut(index).map(|item| &mut item.kind)
        else {
            return;
        };
        let submenu = std::mem::replace(slot, Menu::new("submenu"));
        let selected = submenu.items.iter().position(Item::selectable);
        let parent = cx.weak_entity();
        let entity = cx.new(|cx| OpenMenu {
            parent: Some(parent),
            ..OpenMenu::new(submenu, cx.focus_handle(), selected)
        });
        let subscription =
            cx.subscribe_in(&entity, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_sub(true, window, cx);
            });
        let child_focus = entity.read(cx).focus.clone();
        self.type_ahead.reset();
        self.selected = Some(index);
        self.submenu = Some(OpenSubmenu {
            row: index,
            entity,
            _subscription: subscription,
        });
        set_menu_overlay_focus(window, cx, vec![self.focus.clone(), child_focus.clone()]);
        child_focus.focus(window, cx);
        cx.notify();
    }

    fn close_sub(&mut self, return_to_parent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sub) = self.submenu.take() else {
            return;
        };
        let submenu = sub.entity.update(cx, |child, _| {
            std::mem::replace(&mut child.menu, Menu::new("submenu"))
        });
        if let Some(ItemKind::Submenu(slot)) =
            self.menu.items.get_mut(sub.row).map(|item| &mut item.kind)
        {
            *slot = submenu;
        }
        self.type_ahead.reset();
        if return_to_parent {
            self.selected = Some(sub.row);
        }
        set_menu_overlay_focus(window, cx, vec![self.focus.clone()]);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn row_index(&self, item_id: usize) -> Option<usize> {
        self.menu.items.iter().position(|item| item.id == item_id)
    }

    fn root_builder(&self, cx: &Context<Self>) -> Option<Rebuild> {
        if let Some(parent) = self.parent.as_ref().and_then(WeakEntity::upgrade) {
            let builder = parent.read(cx).menu.builder.clone()?;
            Some((parent, builder))
        } else {
            let builder = self.menu.builder.clone()?;
            Some((cx.entity(), builder))
        }
    }

    fn replace_items(
        &mut self,
        mut new_items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_selected = self.selected;
        let selected_id = old_selected
            .and_then(|index| self.menu.items.get(index))
            .map(|item| item.id);
        let sub_id = self
            .submenu
            .as_ref()
            .and_then(|sub| self.menu.items.get(sub.row))
            .map(|item| item.id);
        let old_items = std::mem::take(&mut self.menu.items);
        let mut used = vec![false; old_items.len()];
        for item in &mut new_items {
            let matched = old_items
                .iter()
                .enumerate()
                .position(|(i, old)| !used[i] && old.label == item.label);
            if let Some(i) = matched {
                used[i] = true;
                item.id = old_items[i].id;
            } else {
                item.id = self.menu.next_id;
                self.menu.next_id += 1;
            }
        }
        self.menu.items = new_items;
        self.selected = selected_id
            .and_then(|id| self.row_index(id))
            .filter(|&index| self.menu.items[index].selectable())
            .or_else(|| {
                old_selected.and_then(|target| nearest_selectable(&self.menu.items, target))
            });
        if let Some(sub) = self.submenu.take() {
            if let Some(row) = sub_id.and_then(|id| self.row_index(id))
                && let Some(item) = self.menu.items.get_mut(row)
                && item.selectable()
                && let ItemKind::Submenu(slot) = &mut item.kind
            {
                let next = std::mem::replace(slot, Menu::new("submenu"));
                sub.entity.update(cx, |child, cx| {
                    child.replace_items(next.items, window, cx);
                });
                self.submenu = Some(OpenSubmenu { row, ..sub });
            } else {
                self.type_ahead.reset();
                set_menu_overlay_focus(window, cx, vec![self.focus.clone()]);
                self.focus.focus(window, cx);
            }
        }
        self.hover_task = None;
        let rows = MenuRows::new(window, cx);
        let min_scroll =
            (self.scroll.bounds().size.height - rows.offset(&self.menu.items)).min(Pixels::ZERO);
        let y = self.scroll.offset().y.clamp(min_scroll, Pixels::ZERO);
        self.scroll.set_offset(point(Pixels::ZERO, y));
        cx.notify();
    }

    fn replace_first_row(&mut self, mut rows: Menu, window: &Window, cx: &mut Context<Self>) {
        let count = rows.items.len();
        let first_new_id = self.menu.next_id;
        self.menu.next_id += count;
        for (index, item) in rows.items.iter_mut().enumerate() {
            item.id = first_new_id + index;
        }
        self.menu.items.splice(..1, rows.items);
        self.selected = self
            .selected
            .filter(|index| *index > 0)
            .map(|index| index - 1 + count)
            .or_else(|| self.menu.items.iter().position(Item::selectable));
        if let Some(sub) = &mut self.submenu {
            sub.row = sub.row - 1 + count;
        }
        self.hover_task = None;
        if let Some(index) = self.submenu.as_ref().map(|sub| sub.row).or(self.selected) {
            let rows = MenuRows::new(window, cx);
            let main_height = self.scroll.bounds().size.height;
            let items = &self.menu.items;
            let top = rows.offset(&items[..index]);
            let height = rows.height(&items[index]);
            let y = self
                .scroll
                .offset()
                .y
                .clamp((main_height - top - height).min(-top), -top);
            let min_scroll = (main_height - rows.offset(items)).min(Pixels::ZERO);
            self.scroll
                .set_offset(point(Pixels::ZERO, y.clamp(min_scroll, Pixels::ZERO)));
            self.scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    fn set_selected(&mut self, next: Option<usize>, cx: &mut Context<Self>) {
        if self.selected == next {
            return;
        }
        self.selected = next;
        if let Some(cb) = self
            .menu
            .dropdown
            .as_ref()
            .and_then(|dropdown| dropdown.on_highlight.clone())
        {
            cb(next, cx);
        }
    }

    fn move_selection(&mut self, command: &str, cx: &mut Context<Self>) {
        self.type_ahead.reset();
        let len = self.menu.items.len();
        if len == 0 {
            return;
        }
        let items = &self.menu.items;
        let next = match command {
            "home" => (0..len).find(|i| items[*i].selectable()),
            "end" => (0..len).rfind(|i| items[*i].selectable()),
            "up" => {
                let current = self.selected.unwrap_or(0);
                (1..=len)
                    .map(|step| (current + len - step) % len)
                    .find(|i| items[*i].selectable())
            }
            "down" => {
                let current = self.selected.unwrap_or(len - 1);
                (1..=len)
                    .map(|step| (current + step) % len)
                    .find(|i| items[*i].selectable())
            }
            _ => self.selected,
        };
        self.set_selected(next, cx);
        if let Some(index) = self.selected {
            self.scroll.scroll_to_item(index);
        }
        tracing::trace!("moved menu selection");
        cx.notify();
    }

    fn letter(&mut self, text: &str, cx: &mut Context<Self>) -> Option<usize> {
        let now = cx.background_executor().now();
        let items = &self.menu.items;
        let len = items.len();
        if len == 0 {
            return None;
        }
        let current = self.selected.unwrap_or(len - 1);
        let mut matches = (1..=len)
            .map(|step| (current + step) % len)
            .filter(|&index| {
                let item = &items[index];
                item.selectable()
                    && item
                        .access_key
                        .as_ref()
                        .is_some_and(|key| key.matches(text))
            });
        let Some(index) = matches.next() else {
            self.type_ahead.push(text, now);
            if let Some(index) = self.type_ahead.find(len, self.selected, |index, prefix| {
                items[index].selectable() && items[index].label.to_lowercase().starts_with(prefix)
            }) {
                self.set_selected(Some(index), cx);
                self.scroll.scroll_to_item(index);
                tracing::trace!("moved menu selection");
                cx.notify();
            }
            return None;
        };
        if matches.next().is_some() {
            self.type_ahead.reset();
            self.set_selected(Some(index), cx);
            self.scroll.scroll_to_item(index);
            tracing::trace!(index, "moved menu selection by access key");
            cx.notify();
            return None;
        }
        Some(index)
    }

    fn prepare_activate(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ElementId, RunItem, Option<Rebuild>)> {
        let item = self
            .menu
            .items
            .get(index)
            .filter(|item| item.selectable())?;
        let rebuild = matches!(item.kind, ItemKind::Check(..))
            .then(|| self.root_builder(cx))
            .flatten();
        let run: RunItem = match &item.kind {
            ItemKind::Entry(run) | ItemKind::Check(_, run) | ItemKind::Action(_, _, Some(run)) => {
                let run = run.clone();
                Box::new(move |window, cx, _| run(window, cx))
            }
            ItemKind::Action(action, focus, None) => {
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
            ItemKind::Submenu(_) => {
                self.open_sub(index, window, cx);
                return None;
            }
            _ => return None,
        };
        Some((self.root_id(cx), run, rebuild))
    }

    fn on_key(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) -> KeyOutcome {
        match command {
            "escape" if self.parent.is_some() => {
                cx.emit(DismissEvent);
                KeyOutcome::None
            }
            "escape" if self.submenu.is_some() => {
                self.close_sub(true, window, cx);
                KeyOutcome::None
            }
            "escape" => KeyOutcome::Close(OverlayCloseReason::Escape),
            "tab" => KeyOutcome::Close(OverlayCloseReason::Tab),
            "left" if self.parent.is_some() => {
                cx.emit(DismissEvent);
                KeyOutcome::None
            }
            "left" | "right" => {
                let forward = command == "right";
                if let Some(index) = self.selected
                    && matches!(self.menu.items[index].kind, ItemKind::Submenu(_))
                {
                    if forward {
                        self.open_sub(index, window, cx);
                    }
                    KeyOutcome::None
                } else {
                    self.bar_on_edge(cx)
                        .map_or(KeyOutcome::None, |edge| KeyOutcome::Edge(edge, forward))
                }
            }
            "run" => self.selected.map_or(KeyOutcome::None, KeyOutcome::Activate),
            "up" | "down" | "home" | "end" => {
                self.move_selection(command, cx);
                KeyOutcome::None
            }
            other => self
                .letter(other, cx)
                .map_or(KeyOutcome::None, KeyOutcome::Activate),
        }
    }

    fn hover_row(
        &mut self,
        item_id: usize,
        over: bool,
        expandable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.row_index(item_id) else {
            return;
        };
        if !over {
            if expandable && self.selected == Some(index) {
                self.hover_task = None;
            }
            return;
        }
        self.type_ahead.reset();
        self.set_selected(Some(index), cx);
        self.hover_task = None;
        if expandable || self.submenu.is_some() {
            self.hover_task = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                // Fails only when the view or window has gone.
                this.update_in(cx, |this, window, cx| {
                    this.hover_task = None;
                    let Some(index) = this.row_index(item_id) else {
                        return;
                    };
                    if this.selected == Some(index) {
                        if expandable {
                            this.open_sub(index, window, cx);
                        } else {
                            this.close_sub(false, window, cx);
                        }
                    }
                })
                .ok();
            }));
        }
        tracing::trace!("hovered menu row");
        cx.notify();
    }

    fn surface_bounds(&self, window: &Window, cx: &App) -> Option<(Point<Pixels>, Size<Pixels>)> {
        let rows = MenuRows::new(window, cx);
        let margin = Space::S8.px(window, cx);
        let viewport = window.viewport_size();
        let available = viewport.height - margin * 2.;
        if let Some(parent_weak) = &self.parent {
            let parent = parent_weak.upgrade()?;
            let parent = parent.read(cx);
            let sub = parent.submenu.as_ref()?;
            let (parent_at, parent_size) = parent.surface_bounds(window, cx)?;
            let top =
                parent_at.y + rows.offset(&parent.menu.items[..sub.row]) + parent.scroll.offset().y;
            let row = Bounds {
                origin: point(parent_at.x, top),
                size: gpui::size(parent_size.width, rows.height(&parent.menu.items[sub.row])),
            };
            let desired = gpui::size(
                surface_width(&self.menu, window, cx),
                rows.surface_height(&self.menu, available),
            );
            let bounds = submenu_bounds(row, desired, window, rows.entry, cx)?;
            return Some((bounds.origin, bounds.size));
        }
        let anchor = self.anchor(cx);
        let gap = Space::S2.px(window, cx);
        let below = viewport.height - margin - (anchor.bottom() + gap).max(margin);
        let above = (anchor.top() - gap).min(viewport.height - margin) - margin;
        let outside = below.max(above);
        let overlap = self.element_anchor
            && (outside < rows.entry
                || (outside < anchor.size.height
                    && rows.surface_height(&self.menu, available) > outside));
        let room = if overlap { available } else { outside };
        if viewport.width <= margin * 2. || room <= Pixels::ZERO {
            return None;
        }
        let width = surface_width(&self.menu, window, cx);
        let height = rows.surface_height(&self.menu, room);
        let at = if overlap {
            let right = viewport.width - margin;
            let bottom = viewport.height - margin;
            point(
                (anchor.left() + gap).clamp(margin, (right - width).max(margin)),
                anchor.top().clamp(margin, (bottom - height).max(margin)),
            )
        } else {
            placement(
                anchor,
                width,
                height,
                viewport,
                self.trigger.is_some(),
                margin,
                gap,
            )
        };
        Some((at, gpui::size(width, height)))
    }
}

fn nearest_selectable(items: &[Item], target: usize) -> Option<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.selectable())
        .min_by_key(|(index, _)| (index.abs_diff(target), usize::from(*index < target)))
        .map(|(index, _)| index)
}

fn activate_item(entity: &WeakEntity<OpenMenu>, item_id: usize, window: &mut Window, cx: &mut App) {
    let Some(menu) = entity.upgrade() else {
        return;
    };
    if !is_active_menu(&menu, window, cx) {
        return;
    }
    let Some(index) = menu.read(cx).row_index(item_id) else {
        return;
    };
    activate_index(&menu, index, window, cx);
}

fn activate_index(menu: &Entity<OpenMenu>, index: usize, window: &mut Window, cx: &mut App) {
    let Some((id, run, rebuild)) =
        menu.update(cx, |this, cx| this.prepare_activate(index, window, cx))
    else {
        return;
    };
    let span = tracing::info_span!("menu-run", id = %id, item = index);
    let Some((root, builder)) = rebuild else {
        let _group = span.enter();
        close_top_window_overlay(window, cx, OverlayCloseReason::Run);
        run(window, cx, &span);
        return;
    };
    span.in_scope(|| run(window, cx, &span));
    window.defer(cx, move |window, cx| {
        if active(window, cx).is_none_or(|current| current != root) {
            return;
        }
        let _group = span.enter();
        let origin = window_overlay_origin_for(&root.read(cx).focus, window, cx);
        let mut next = builder(Menu::new(id), window, cx);
        next.resolve_actions(origin.as_ref(), window, cx);
        root.update(cx, |this, cx| {
            this.replace_items(next.items, window, cx);
        });
        tracing::debug!("rebuilt persistent menu");
    });
}

fn handle_key(entity: &WeakEntity<OpenMenu>, command: &str, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    let (Some(menu), Some(root)) = (entity.upgrade(), active(window, cx)) else {
        return;
    };
    if root != menu
        && !root
            .read(cx)
            .submenu
            .as_ref()
            .is_some_and(|sub| sub.entity == menu)
    {
        return;
    }
    root.update(cx, |root, _| root.hover_task = None);
    let outcome = menu.update(cx, |this, cx| this.on_key(command, window, cx));
    match outcome {
        KeyOutcome::None => {}
        KeyOutcome::Close(reason) => close_top_window_overlay(window, cx, reason),
        KeyOutcome::Activate(index) => activate_index(&menu, index, window, cx),
        KeyOutcome::Edge(edge, forward) => edge(forward, window, cx),
    }
    cx.stop_propagation();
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

impl<F: Fn(Size<Pixels>, &Window, &App) -> Point<Pixels>> WindowPlacement<F> {
    pub(super) fn new(child: impl IntoElement, origin: F) -> Self {
        Self {
            child: child.into_any_element(),
            origin,
        }
    }
}

impl<F: Fn(Size<Pixels>, &Window, &App) -> Point<Pixels> + 'static> Element for WindowPlacement<F> {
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
        let origin = (self.origin)(bounds.size, window, cx);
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

pub(super) fn surface_min_width(window: &Window, cx: &App) -> Pixels {
    let room = window.viewport_size().width - Space::S8.px(window, cx) * 2.;
    rems(12.5)
        .to_pixels(window.rem_size())
        .min(room.max(Pixels::ZERO))
}

fn item_indicator(item: &Item) -> Option<IconName> {
    match item.kind {
        ItemKind::Submenu(_) => Some(IconName::ChevronRight),
        _ if item.check_state() == Some(true) => Some(IconName::Check),
        _ => None,
    }
}

fn menu_text_width(window: &Window) -> impl Fn(SharedString) -> Pixels + '_ {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    move |text| {
        let run = style.to_run(text.len());
        window
            .text_system()
            .shape_line(text, font_size, &[run], None)
            .width()
            .ceil()
    }
}

// Reserve icon and indicator slots across entries so labels and key hints stay aligned.
fn menu_slots(menu: &Menu, window: &Window) -> (Pixels, Pixels) {
    let dropdown = menu.dropdown.is_some();
    let icon_width = IconSize::Small.rems().to_pixels(window.rem_size());
    let leading = if menu
        .items
        .iter()
        .any(|item| item.icon.is_some() || (dropdown && item.check_state() == Some(true)))
    {
        icon_width
    } else {
        Pixels::ZERO
    };
    let trailing = if !dropdown && menu.items.iter().any(|item| item_indicator(item).is_some()) {
        icon_width
    } else {
        Pixels::ZERO
    };
    (leading, trailing)
}

fn slot_width(width: Pixels, gap: Pixels) -> Pixels {
    if width > Pixels::ZERO {
        width + gap
    } else {
        Pixels::ZERO
    }
}

fn surface_width(menu: &Menu, window: &Window, cx: &App) -> Pixels {
    let gap = Space::S8.px(window, cx);
    let available = window.viewport_size().width - gap * 2.;
    if menu.dropdown.is_some() {
        return (window.rem_size() * 20.).min(available);
    }
    let text_width = menu_text_width(window);
    let (leading, trailing) = menu_slots(menu, window);
    menu.items
        .iter()
        .filter(|item| !matches!(item.kind, ItemKind::Separator))
        .map(|item| {
            let mut width = 2. * (gap + Space::S4.px(window, cx)) + text_width(item.label.clone());
            if !matches!(item.kind, ItemKind::Header) {
                width += slot_width(leading, gap) + slot_width(trailing, gap);
            }
            if let Some(keys) = shortcut(item, window, cx) {
                width += text_width(keys.into()) + gap;
            }
            width
        })
        .fold(surface_min_width(window, cx), Pixels::max)
        .min(available)
}

fn placement(
    anchor: Bounds<Pixels>,
    width: Pixels,
    height: Pixels,
    viewport: gpui::Size<Pixels>,
    button: bool,
    margin: Pixels,
    gap: Pixels,
) -> Point<Pixels> {
    let right = viewport.width - margin;
    let bottom = viewport.height - margin;
    let x = anchor.left() + gap;
    let y = anchor.bottom() + gap;
    point(
        (if x + width <= right {
            x
        } else if button {
            anchor.right() - width
        } else {
            anchor.left() - width - gap
        })
        .clamp(margin, (right - width).max(margin)),
        (if y + height <= bottom {
            y
        } else {
            anchor.top() - height - gap
        })
        .clamp(margin, (bottom - height).max(margin)),
    )
}

fn submenu_bounds(
    row: Bounds<Pixels>,
    desired: Size<Pixels>,
    window: &Window,
    minimum_height: Pixels,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let viewport = window.viewport_size();
    let margin = Space::S8.px(window, cx);
    let gap = Space::S2.px(window, cx);
    let right_edge = viewport.width - margin;
    let bottom_edge = viewport.height - margin;
    let right_start = row.right() + gap;
    let left_end = row.left() - gap;
    let right_room = right_edge - right_start;
    let left_room = left_end - margin;

    // Prefer a full-width submenu on the right, then on the left. When
    // neither side fits, use the wider side without crossing the parent row.
    let on_right =
        desired.width <= right_room || (desired.width > left_room && right_room >= left_room);
    let room = if on_right { right_room } else { left_room };
    let width = desired.width.min(room);
    if room >= surface_min_width(window, cx) {
        let x = if on_right {
            right_start
        } else {
            left_end - width
        };
        let y = row
            .top()
            .clamp(margin, (bottom_edge - desired.height).max(margin));
        return Some(Bounds {
            origin: point(x, y),
            size: gpui::size(width, desired.height),
        });
    }

    // A near-full-width parent leaves no usable side. Stack the submenu
    // above or below its row, leaving that row and its hovered pointer clear.
    let below_start = (row.bottom() + gap).max(margin);
    let above_end = (row.top() - gap).min(bottom_edge);
    let below = bottom_edge - below_start;
    let above = above_end - margin;
    let use_below = desired.height <= below || below >= above;
    let height = desired.height.min(if use_below { below } else { above });
    if height < minimum_height.min(desired.height) {
        return None;
    }
    let y = if use_below {
        below_start
    } else {
        above_end - height
    };
    Some(Bounds {
        origin: point(
            row.left()
                .clamp(margin, (right_edge - desired.width).max(margin)),
            y,
        ),
        size: gpui::size(desired.width, height),
    })
}

fn key_action<A: Action>(
    entity: &WeakEntity<OpenMenu>,
    command: &'static str,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    let entity = entity.clone();
    move |_, w, cx| handle_key(&entity, command, w, cx)
}

impl Render for OpenMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((at, size)) = self.surface_bounds(window, cx) else {
            return div().absolute().into_any_element();
        };
        let rows = MenuRows::new(window, cx);
        let surface = render_surface(self, cx.weak_entity(), at, size, rows, window, cx);
        if self.parent.is_some() {
            return surface.into_any_element();
        }
        let shell = div()
            .absolute()
            .inset_0()
            .id("yard-menu-overlay")
            .child(surface)
            .children(self.submenu.as_ref().map(|sub| sub.entity.clone()));
        deferred(shell).with_priority(3).into_any_element()
    }
}

fn render_surface(
    view: &OpenMenu,
    entity: WeakEntity<OpenMenu>,
    at: Point<Pixels>,
    size: gpui::Size<Pixels>,
    rows: MenuRows,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = cx.theme().colors();
    let scroll = view.scroll.clone();
    let focus = view.focus.clone();
    let selected = view.selected;
    let expanded = view.submenu.as_ref().map(|sub| sub.row);
    let menu = &view.menu;
    // A new scroll handle has no viewport yet when GPUI consumes scroll_to_item.
    if scroll.bounds().size.height == Pixels::ZERO
        && let Some(index) = selected
    {
        let row_bottom = rows.offset(&menu.items[..=index]);
        let offset =
            (row_bottom - size.height.max(rows.height(&menu.items[index]))).max(Pixels::ZERO);
        scroll.set_offset(point(Pixels::ZERO, -offset));
    }
    let surface_id = if view.parent.is_some() {
        "menu-submenu"
    } else {
        "menu-surface"
    };
    let entries: Vec<_> = menu
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.id, item_node(item, expanded == Some(i), window, cx)))
        .collect();
    let gap = Space::S8.px(window, cx);
    let padding = gap.min(size.width / 4.);
    let inset = Space::S4.px(window, cx).min(size.width / 8.);
    let text_width = menu_text_width(window);
    let (leading, trailing) = menu_slots(menu, window);
    let scale = window.scale_factor();
    let row_ids = Rc::new(RefCell::new(Vec::new()));
    let accessibility_rows = row_ids.clone();
    let row_scroll = scroll.clone();
    let row_menu = entity.clone();
    let actions = canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            for (row_id, node_id, action) in row_ids.borrow_mut().drain(..) {
                let row_menu = row_menu.clone();
                window.on_a11y_action(node_id, action, move |_, window, cx| {
                    if action == A11yAction::Click {
                        activate_item(&row_menu, row_id, window, cx);
                    } else if let Some(menu) = row_menu.upgrade()
                        && is_active_menu(&menu, window, cx)
                    {
                        menu.update(cx, |this, cx| {
                            let Some(index) = this.row_index(row_id) else {
                                return;
                            };
                            if action == A11yAction::Expand {
                                this.scroll.scroll_to_item(index);
                                this.open_sub(index, window, cx);
                                cx.notify();
                            } else if this.submenu.as_ref().is_some_and(|sub| sub.row == index) {
                                this.close_sub(true, window, cx);
                            }
                        });
                    }
                });
            }
        },
    )
    .absolute();
    let scroller = div()
        .id(surface_id)
        .debug_selector(move || surface_id.into())
        .size_full()
        .occlude()
        .track_focus(&focus)
        .key_context("Menu YardOverlay")
        .on_action(key_action::<MenuUp>(&entity, "up"))
        .on_action(key_action::<MenuDown>(&entity, "down"))
        .on_action(key_action::<MenuHome>(&entity, "home"))
        .on_action(key_action::<MenuEnd>(&entity, "end"))
        .on_action(key_action::<MenuRun>(&entity, "run"))
        .on_action(key_action::<MenuLeft>(&entity, "left"))
        .on_action(key_action::<MenuRight>(&entity, "right"))
        .on_action(key_action::<MenuEscape>(&entity, "escape"))
        .on_action(key_action::<MenuTab>(&entity, "tab"))
        .on_key_down({
            let entity = entity.clone();
            move |event, w, cx| {
                let stroke = &event.keystroke;
                if !stroke.modifiers.control
                    && !stroke.modifiers.alt
                    && !stroke.modifiers.platform
                    && let Some(text) = &stroke.key_char
                    && text.chars().count() == 1
                    && text.chars().all(|ch| !ch.is_whitespace())
                {
                    handle_key(&entity, &text.to_lowercase(), w, cx);
                }
            }
        })
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .role(Role::Menu)
        .a11y_synthetic_children(move |tree| {
            for (index, (row_id, node)) in entries.iter().enumerate() {
                let id = tree.synthetic_node_id(*row_id);
                let mut node = node.clone();
                set_row_a11y_bounds(&mut node, &row_scroll, index, scale);
                for action in [A11yAction::Click, A11yAction::Expand, A11yAction::Collapse] {
                    if node.supports_action(action) {
                        accessibility_rows.borrow_mut().push((*row_id, id, action));
                    }
                }
                tree.push_child(id, node);
                if selected == Some(index) {
                    tree.parent_node().set_active_descendant(id);
                }
            }
        })
        .when(view.parent.is_none(), |div| {
            let main = entity.clone();
            div.on_mouse_down_out(move |event, window, cx| {
                let Some(menu) = main.upgrade() else {
                    return;
                };
                let ignore = {
                    let view = menu.read(cx);
                    view.submenu.as_ref().is_some_and(|sub| {
                        sub.entity
                            .read(cx)
                            .scroll
                            .bounds()
                            .contains(&event.position)
                    }) || (event.button == MouseButton::Left
                        && view.trigger.is_some()
                        && view.anchor(cx).contains(&event.position))
                };
                if ignore {
                    return;
                }
                if window_overlay_has_child("popover", window, cx)
                    && popover_contains_point(event.position, window, cx)
                    && let Some(origin) = window_overlay_origin(window, cx)
                {
                    focus_window_overlay_origin(Some(&origin), window, cx);
                }
                close_top_window_overlay(window, cx, OverlayCloseReason::Outside);
            })
        })
        .when_some(view.parent.clone(), |surface, parent| {
            surface.on_hover(move |entered, _, cx| {
                if *entered {
                    // Fails only when the view or window has gone.
                    parent
                        .update(cx, |parent, cx| {
                            parent.hover_task = None;
                            if let Some(row) = parent.submenu.as_ref().map(|sub| sub.row) {
                                parent.type_ahead.reset();
                                parent.selected = Some(row);
                                cx.notify();
                            }
                        })
                        .ok();
                }
            })
        })
        .children(menu.items.iter().enumerate().map(|(index, item)| {
            let click = entity.clone();
            let hover = entity.clone();
            let expandable = matches!(item.kind, ItemKind::Submenu(_));
            let mut keys = shortcut(item, window, cx);
            let indicator = item_indicator(item);
            let indicator_color = if let Some(p) = crate::forced_colors::active_palette(cx)
                && !item.disabled
                && selected == Some(index)
            {
                gpui::Hsla::from(p.highlight_text)
            } else if item.disabled {
                colors.icon_disabled
            } else {
                colors.icon_muted
            };
            let dropdown = menu.dropdown.is_some();
            let option_selector = dropdown.then(|| format!("MENU_ITEM-{}", item.label));
            let (mut leading, mut trailing) = if matches!(item.kind, ItemKind::Header) {
                (Pixels::ZERO, Pixels::ZERO)
            } else {
                (leading, trailing)
            };
            if !item.label.is_empty() {
                let first = item.label.graphemes(true).next().unwrap_or_default();
                let minimum_label = if first.len() < item.label.len() {
                    text_width(format!("{first}…").into()) // ui-rules: label truncation text
                } else {
                    text_width(item.label.clone())
                };
                let mut room = size.width
                    - 2. * (padding + inset)
                    - minimum_label
                    - slot_width(leading, gap)
                    - slot_width(trailing, gap);
                let key_width = keys
                    .as_ref()
                    .map_or(Pixels::ZERO, |keys| text_width(keys.clone().into()) + gap);

                // Prefer a visible label, then the leading slot, indicator, and shortcut.
                if room < key_width {
                    keys = None;
                }
                if room < Pixels::ZERO {
                    room += slot_width(trailing, gap);
                    trailing = Pixels::ZERO;
                    if room < Pixels::ZERO {
                        leading = Pixels::ZERO;
                    }
                }
            }
            let row_id = item.id;
            let row = div()
                .id(row_id)
                .debug_selector(move || format!("menu-row-{index}"))
                .h(rows.height(item))
                .flex_shrink_0()
                .w_full()
                .px(inset)
                .py(Space::S2.rems(cx) * 0.5)
                .flex()
                .items_center()
                .when(item.selectable(), |row| {
                    row.on_click(move |_, w, cx| activate_item(&click, row_id, w, cx))
                        .on_hover(move |over, w, cx| {
                            // Fails only when the view or window has gone.
                            hover
                                .update(cx, |this, cx| {
                                    this.hover_row(row_id, *over, expandable, w, cx);
                                })
                                .ok();
                        })
                });
            if matches!(item.kind, ItemKind::Separator) {
                // ui-rules: 1 px menu separator
                row.child(div().w_full().h(px(1.)).bg(colors.border_variant))
            } else {
                let color = if item.disabled {
                    TextColor::Disabled
                } else if matches!(item.kind, ItemKind::Header) {
                    TextColor::Muted
                } else {
                    TextColor::Default
                };
                row.child(
                    div()
                        .id("content")
                        .when_some(option_selector, |row, selector| {
                            row.debug_selector(move || selector)
                        })
                        .flex()
                        .items_center()
                        .w_full()
                        .h_full()
                        .px(padding)
                        .gap(gap)
                        .rounded_sm()
                        .when_some(crate::forced_colors::active_palette(cx), |row, p| {
                            let highlight_text = gpui::Hsla::from(p.highlight_text);
                            row.text_color(if item.disabled {
                                colors.text_disabled
                            } else if selected == Some(index) {
                                highlight_text
                            } else {
                                colors.text
                            })
                            .when(item.selectable(), |row| {
                                row.group("forced-menu")
                                    .group_hover("forced-menu", move |s| {
                                        s.text_color(highlight_text)
                                    })
                                    .group_active("forced-menu", move |s| {
                                        s.text_color(highlight_text)
                                            .border_b_2()
                                            .border_color(colors.border_selected)
                                    })
                            })
                        })
                        .when(selected == Some(index), |row| {
                            row.bg(colors.ghost_element_selected).when(
                                crate::forced_colors_active(cx),
                                |row| {
                                    row.relative().child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .border_1()
                                            .border_color(colors.border_selected),
                                    )
                                },
                            )
                        })
                        .when(item.selectable(), |row| {
                            row.hover(|style| style.bg(colors.ghost_element_hover))
                                .active(|style| style.bg(colors.ghost_element_active))
                        })
                        .children((leading > Pixels::ZERO).then(|| {
                            div()
                                .flex_none()
                                .w(leading)
                                .children((dropdown && indicator == Some(IconName::Check)).then(
                                    || {
                                        Icon::new(IconName::Check)
                                            .size(IconSize::Small)
                                            .tint(indicator_color)
                                    },
                                ))
                                .children(
                                    item.icon.clone().map(|icon| {
                                        Icon::new(icon).size(IconSize::Small).color(color)
                                    }),
                                )
                        }))
                        .child(
                            div()
                                .debug_selector(move || format!("menu-row-{index}-label"))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Label::new(item.label.clone())
                                        .color(color)
                                        .truncate()
                                        .underline_range(
                                            item.access_key.as_ref().map(MenuAccessKey::range),
                                        ),
                                ),
                        )
                        .children(keys.map(|keys| {
                            div().flex_none().child(
                                Label::new(keys)
                                    .size(LabelSize::Small)
                                    .color(if item.disabled {
                                        TextColor::Disabled
                                    } else {
                                        TextColor::Muted
                                    })
                                    .truncate(),
                            )
                        }))
                        .children((trailing > Pixels::ZERO).then(|| {
                            div().flex_none().w(trailing).flex().justify_end().children(
                                indicator.map(|icon| {
                                    Icon::new(icon).size(IconSize::Small).tint(indicator_color)
                                }),
                            )
                        })),
                )
            }
        }))
        .child(actions);
    // Keep the decorative border out of the row viewport and its scroll geometry.
    let child = div()
        .absolute()
        .w(size.width)
        .h(size.height)
        .child(raised_frame(div(), cx).absolute().inset_0())
        .child(scroller);
    WindowPlacement::new(child, move |_, _, _| at)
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
                MenuOpen::Pointer,
                None,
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
    attach_context_menu_actions(element.child(bounds_probe(bounds)), move |w, cx| {
        let (menu, caret) = builder(None, w, cx)?;
        Some((menu, caret.unwrap_or_else(|| anchor.get())))
    })
}

pub(super) fn attach_context_menu_actions<T: StatefulInteractiveElement>(
    element: T,
    build: impl Fn(&mut Window, &mut App) -> Option<(Menu, Bounds<Pixels>)> + Clone + 'static,
) -> T {
    let open = move |via: MenuOpen, w: &mut Window, cx: &mut App| {
        if let Some((menu, anchor)) = build(w, cx) {
            menu.open_at(w, cx, anchor, via, None, None);
            cx.stop_propagation();
        }
    };
    let keyboard = open.clone();
    let accessible = open.clone();
    element
        .on_action(move |_: &OpenContextMenu, w, cx| keyboard(MenuOpen::Keyboard, w, cx))
        .on_action(move |_: &AccessibleContextMenu, w, cx| {
            accessible(MenuOpen::Accessibility, w, cx)
        })
        .on_a11y_action(gpui::accesskit::Action::ShowContextMenu, move |_, w, cx| {
            open(MenuOpen::Accessibility, w, cx);
        })
}

gpui::actions!(yard_context_menu, [AccessibleContextMenu]);

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn show_context_menu_for_element(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    focus.dispatch_action(&AccessibleContextMenu, window, cx);
}

pub(super) fn open_on_mount(
    id: ElementId,
    window: &mut Window,
    cx: &mut App,
    open: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    window.use_keyed_state((id, "open-on-mount"), cx, |window, cx| {
        window.defer(cx, open);
    });
}

type BuildMenu = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

#[derive(IntoElement)]
pub struct MenuButton {
    id: ElementId,
    label: SharedString,
    build: Option<BuildMenu>,
    initially_open: bool,
}

impl MenuButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            build: None,
            initially_open: false,
        }
    }
    pub fn menu(mut self, build: impl Fn(&mut Window, &mut App) -> Menu + 'static) -> Self {
        self.build = Some(Rc::new(build));
        self
    }
    /// Opens the menu after the trigger is first laid out.
    pub fn initially_open(mut self) -> Self {
        self.initially_open = true;
        self
    }

    pub(crate) fn is_expanded(&self, window: &Window, cx: &App) -> bool {
        active(window, cx).is_some_and(|state| state.read(cx).trigger.as_ref() == Some(&self.id))
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn a11y_node(&self, window: &Window, cx: &App) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(self.label.to_string());
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(self.is_expanded(window, cx));
        node
    }
}

impl RenderOnce for MenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let expanded = active(window, cx)
            .is_some_and(|state| state.read(cx).trigger.as_ref() == Some(&self.id));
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
        let action = move |via: MenuOpen, w: &mut Window, cx: &mut App| {
            if active(w, cx).is_some_and(|state| state.read(cx).trigger.as_ref() == Some(&id)) {
                close_top_window_overlay(w, cx, OverlayCloseReason::Toggle);
            } else if let Some(build) = &self.build {
                let before = window_overlay_origin(w, cx);
                let origin = window_overlay_origin_for(&own_focus, w, cx);
                close_window_overlay(w, cx, OverlayCloseReason::Replaced);
                focus_window_overlay_origin(origin.as_ref(), w, cx);
                build(w, cx).open_at(w, cx, bounds.get(), via, Some(id.clone()), before);
            }
            cx.stop_propagation();
        };
        if self.initially_open {
            let action = action.clone();
            open_on_mount(self.id.clone(), window, cx, move |w, cx| {
                action(MenuOpen::ButtonKeyboard, w, cx)
            });
        }
        let button = Button::new(self.id, self.label)
            .with_focus_handle(focus)
            .on_click_event({
                let action = action.clone();
                move |event, w, cx| action(MenuOpen::from_click(event), w, cx)
            })
            .render_control(window, cx, move |button, window, cx| {
                PopupTrigger::new(
                    button
                        .aria_expanded(expanded)
                        .render(window, cx)
                        .into_element(),
                    HasPopup::Menu,
                )
                .into_any_element()
            });
        div()
            .relative()
            .flex_none()
            .self_start()
            .key_context("YardMenuButton")
            .on_action(move |_: &OpenMenuButton, w, cx| action(MenuOpen::ButtonKeyboard, w, cx))
            .child(button)
            .child(bounds_probe(probe))
    }
}
