use super::*;
use gpui::{
    AnyElement, DismissEvent, Display, Focusable, LayoutId, ManagedView, Position, Style,
    WeakFocusHandle, WindowId, deferred, point, rems,
};
use yard_ui::{Icon, IconId, OverlayCloseReason};

/// The side of the title bar or the status bar that holds an item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Left,
    Center,
    Right,
}

/// The end of the Activity Bar that holds an item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    Top,
    Bottom,
}

/// The bar, and its place in it, where an item is drawn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Bar {
    Title(Side),
    Status(Side),
    Activity(End),
    Tabs(String),
}

impl Bar {
    /// Places an item at the end of the named tabs node’s bar.
    pub fn tabs(node: impl Into<String>) -> Self {
        Self::Tabs(node.into())
    }

    fn names(&self) -> (&'static str, &str) {
        let side = |side| match side {
            Side::Left => "left",
            Side::Center => "center",
            Side::Right => "right",
        };
        match self {
            Self::Title(at) => ("title", side(*at)),
            Self::Status(at) => ("status", side(*at)),
            Self::Activity(End::Top) => ("activity", "top"),
            Self::Activity(End::Bottom) => ("activity", "bottom"),
            Self::Tabs(node) => ("tabs", node),
        }
    }

    fn region(&self) -> Region {
        match self {
            Self::Title(_) => Region::TitleBar,
            Self::Status(_) => Region::StatusBar,
            Self::Activity(_) => Region::ActivityBar,
            Self::Tabs(_) => Region::Body,
        }
    }

    /// Where a popup goes: toward the inside of the window, attached to the
    /// item, and lined up with the item's side or its center.
    fn popup_origin(
        &self,
        item: Bounds<Pixels>,
        size: Size<Pixels>,
        viewport: Size<Pixels>,
        margin: Pixels,
    ) -> Point<Pixels> {
        let (x_room, y_room) = (
            (margin, viewport.width - margin),
            (margin, viewport.height - margin),
        );
        let x_span = (item.left(), item.right());
        let y_span = (item.top(), item.bottom());
        let aligned = |side| match side {
            Side::Left => Align::Start,
            Side::Center => Align::Center,
            Side::Right => Align::End,
        };
        match self {
            Self::Title(side) => point(
                along(x_span, size.width, x_room, aligned(*side)),
                outward(y_span, size.height, y_room, true),
            ),
            Self::Tabs(_) => point(
                // Keep the item edge when it fits in the window, including
                // the tab bar end slot, whose inset is smaller than a popup margin.
                along(
                    x_span,
                    size.width,
                    (
                        margin.min(item.left()),
                        (viewport.width - margin).max(item.right()),
                    ),
                    Align::End,
                ),
                outward(y_span, size.height, y_room, true),
            ),
            Self::Status(side) => point(
                along(x_span, size.width, x_room, aligned(*side)),
                outward(y_span, size.height, y_room, false),
            ),
            Self::Activity(end) => point(
                outward(x_span, size.width, x_room, true),
                along(
                    y_span,
                    size.height,
                    y_room,
                    match end {
                        End::Top => Align::Start,
                        End::Bottom => Align::End,
                    },
                ),
            ),
        }
    }
}

#[derive(Clone, Copy)]
enum Align {
    Start,
    Center,
    End,
}

fn fit(origin: Pixels, size: Pixels, (low, high): (Pixels, Pixels)) -> Pixels {
    origin.min(high - size).max(low)
}

/// Lined up with the item along the bar, then moved inside the room.
fn along(
    (start, end): (Pixels, Pixels),
    size: Pixels,
    room: (Pixels, Pixels),
    align: Align,
) -> Pixels {
    let origin = match align {
        Align::Start => start,
        Align::Center => (start + end - size) / 2.,
        Align::End => end - size,
    };
    fit(origin, size, room)
}

/// Past the item toward the inside, or flipped to its other side when that
/// overflows less, then moved inside the room.
fn outward(
    (start, end): (Pixels, Pixels),
    size: Pixels,
    room: (Pixels, Pixels),
    after: bool,
) -> Pixels {
    let overflow = |origin: Pixels| {
        (room.0 - origin).max(Pixels::ZERO) + (origin + size - room.1).max(Pixels::ZERO)
    };
    let (preferred, flipped) = if after {
        (end, start - size)
    } else {
        (start - size, end)
    };
    let origin = if overflow(flipped) < overflow(preferred) {
        flipped
    } else {
        preferred
    };
    fit(origin, size, room)
}

type OnDismiss = Rc<dyn Fn(&mut Window, &mut App)>;
type PopupFactory = Rc<dyn Fn(&mut Window, &mut App) -> PopupView>;
type ShowPopup = Box<dyn FnOnce(&mut Window, &mut App, OnDismiss) -> ShownPopup>;

/// The view of an item's popup: an entity that takes the focus and closes
/// itself with `DismissEvent`, made with `.into()`.
pub struct PopupView(ShowPopup);

impl<V: ManagedView> From<Entity<V>> for PopupView {
    fn from(view: Entity<V>) -> Self {
        Self(Box::new(move |window, cx, on_dismiss| {
            let focus = view.focus_handle(cx);
            let dismiss = window.subscribe(&view, cx, move |_, _: &DismissEvent, window, cx| {
                on_dismiss(window, cx)
            });
            ShownPopup {
                view: view.into(),
                focus,
                _dismiss: dismiss,
            }
        }))
    }
}

struct ShownPopup {
    view: AnyView,
    focus: FocusHandle,
    _dismiss: Subscription,
}

const MAX_LABEL_REMS: f32 = 15.;

#[derive(Clone)]
enum ClickKind {
    Action(Rc<dyn Action>),
    Popup(PopupFactory),
}

impl ClickKind {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Action(a), Self::Action(b)) => a.partial_eq(b.as_ref()),
            (Self::Popup(a), Self::Popup(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// What a click on an item does.
#[derive(Clone)]
pub struct Click(ClickKind);

impl Click {
    /// Dispatches the action from the item.
    pub fn action(action: impl Action) -> Self {
        Self(ClickKind::Action(Rc::new(action)))
    }

    /// Opens or closes a popup whose view is created at each opening and
    /// dropped at its closing.
    pub fn popup(build: impl Fn(&mut Window, &mut App) -> PopupView + 'static) -> Self {
        Self(ClickKind::Popup(Rc::new(build)))
    }
}

/// An icon, a short text, a tooltip, and a click, drawn by the shell in a bar.
#[derive(Clone)]
pub struct Item {
    id: String,
    bar: Bar,
    icon: Option<IconId>,
    text: Option<SharedString>,
    tooltip: Option<SharedString>,
    order: i32,
    click: Option<Click>,
    shell_content: Option<Rc<ShellItemContent>>,
}

/// The shell reads its own dynamic item content on redraw.
pub(crate) struct ShellItemContent {
    pub visible: fn(&App) -> bool,
    pub name: fn(&App) -> SharedString,
    pub render: fn(FocusHandle, bool, SharedString, Option<Pixels>) -> AnyElement,
    pub activation_changed: fn(&mut Window, &mut App),
    pub activates: fn(&gpui::KeyDownEvent) -> bool,
}

impl Item {
    /// An item on the left of the status bar until `at` places it elsewhere.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            bar: Bar::Status(Side::Left),
            icon: None,
            text: None,
            tooltip: None,
            order: 0,
            click: None,
            shell_content: None,
        }
    }

    pub fn at(mut self, bar: Bar) -> Self {
        self.bar = bar;
        self
    }

    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A short text. An empty or blank text counts as no text.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.text = (!text.trim().is_empty()).then_some(text);
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn on_click(mut self, click: Click) -> Self {
        self.click = Some(click);
        self
    }

    #[allow(
        dead_code,
        reason = "used by the shell background jobs item under review"
    )]
    pub(crate) fn shell_content(mut self, content: ShellItemContent) -> Self {
        self.shell_content = Some(Rc::new(content));
        self
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn problem(&self) -> Option<&'static str> {
        if matches!(&self.bar, Bar::Tabs(node) if node.trim().is_empty()) {
            Some("a tabs item needs a non-blank node id")
        } else if matches!(self.bar, Bar::Activity(_)) && self.icon.is_none() {
            Some("an Activity Bar item needs an icon")
        } else if self.icon.is_none() && self.text.is_none() {
            Some("an item needs an icon or a text")
        } else {
            None
        }
    }

    /// Its text, else its tooltip, else its id.
    fn name(&self) -> SharedString {
        self.text
            .clone()
            .or_else(|| self.tooltip.clone())
            .unwrap_or_else(|| self.id.clone().into())
    }

    fn same_as(&self, other: &Self) -> bool {
        self.bar == other.bar
            && self.icon == other.icon
            && self.text == other.text
            && self.tooltip == other.tooltip
            && self.order == other.order
            && match (&self.click, &other.click) {
                (None, None) => true,
                (Some(a), Some(b)) => a.0.same(&b.0),
                _ => false,
            }
            && match (&self.shell_content, &other.shell_content) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                _ => false,
            }
    }
}

struct RegisteredItem {
    owner: String,
    item: Item,
    hidden: bool,
}

struct OpenPopup {
    id: ItemKey,
    /// The item's id, for the logs.
    name: String,
    owner: String,
    view: ShownPopup,
    /// Tracked on the popup's surface: its subtree is everything the popup draws.
    surface: FocusHandle,
    restore_previous: bool,
    /// What had the focus before the popup opened.
    previous: Option<WeakFocusHandle>,
}

#[derive(Default)]
struct ItemLayout {
    bounds: Bounds<Pixels>,
    hit_bounds: Bounds<Pixels>,
    offered_width: Option<Pixels>,
    truncated: bool,
}

#[derive(Default)]
pub(super) struct ItemWindow {
    popup: Option<OpenPopup>,
    items: BTreeMap<ItemKey, ItemLayout>,
}

#[derive(Default)]
struct ItemRegistry {
    items: BTreeMap<String, RegisteredItem>,
}

impl gpui::Global for ItemRegistry {}

gpui::actions!(yard, [CloseItemPopup]);

#[derive(Clone, Copy)]
pub(super) enum PopupCloseReason {
    Overlay(OverlayCloseReason),
    RegisteredAgain,
    Updated,
    Hidden,
    Escape,
    ItemClicked,
    DismissedByView,
    ModalOpened,
    ItemNoLongerShown,
    FocusLeft,
    NoRoom,
    ClickOutside,
}

impl PopupCloseReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Overlay(reason) => reason.as_str(),
            Self::RegisteredAgain => "item registered again",
            Self::Updated => "item updated",
            Self::Hidden => "item hidden",
            Self::Escape => "escape",
            Self::ItemClicked => "item clicked",
            Self::DismissedByView => "dismissed by its view",
            Self::ModalOpened => "modal opened",
            Self::ItemNoLongerShown => "item no longer shown",
            Self::FocusLeft => "focus left",
            Self::NoRoom => OverlayCloseReason::NoRoom.as_str(),
            Self::ClickOutside => "click outside",
        }
    }

    fn restores_focus(self) -> bool {
        !matches!(
            self,
            Self::Overlay(_) | Self::ModalOpened | Self::FocusLeft | Self::ClickOutside
        )
    }
}

impl Extension {
    /// Registers an item in a window bar, in every window.
    pub fn register_item(&self, cx: &mut App, item: Item) {
        let (bar, side) = item.bar.names();
        let _group = tracing::info_span!(
            "item-register",
            extension = self.name,
            id = item.id,
            bar,
            side
        )
        .entered();
        if let Some(reason) = item.problem() {
            tracing::error!(reason, "item refused");
            log::error!("item {:?} of {} is refused: {reason}", item.id, self.name);
            return;
        }
        let registry = cx.default_global::<ItemRegistry>();
        let hidden = match registry.items.get(&item.id) {
            Some(existing) if existing.owner != self.name => {
                let owner = existing.owner.clone();
                tracing::error!(owner, "item id already registered");
                log::error!("item {:?} is already registered by {owner}", item.id);
                return;
            }
            Some(existing) => Some(existing.hidden),
            None => None,
        };
        let region = item.bar.region();
        let id = item.id.clone();
        registry.items.insert(
            id.clone(),
            RegisteredItem {
                owner: self.name.clone(),
                item,
                hidden: hidden.unwrap_or(false),
            },
        );
        if !side_bars::config(cx).includes(region) {
            tracing::info!(?region, reason = "region left out", "item not shown");
        }
        if hidden.is_some() {
            close_everywhere(cx, id, PopupCloseReason::RegisteredAgain);
            tracing::debug!("registered again");
        } else {
            tracing::debug!("registered");
        }
        redraw_everywhere(cx);
    }

    /// Changes one of this extension's items in every window. The closure gets
    /// the item and returns it changed.
    pub fn update_item(&self, cx: &mut App, id: &str, update: impl FnOnce(Item) -> Item) {
        let _group = tracing::info_span!("item-update", extension = self.name, id).entered();
        let Some(current) = self.own_item(cx, id) else {
            return;
        };
        let mut updated = update(current.clone());
        updated.id = id.into();
        if let Some(reason) = updated.problem() {
            tracing::info!(reason, "update refused");
            return;
        }
        if updated.same_as(&current) {
            tracing::debug!("unchanged");
            return;
        }
        let close_popup = current.bar != updated.bar
            || !matches!(updated.click, Some(Click(ClickKind::Popup(_))));
        if let Some(entry) = cx.global_mut::<ItemRegistry>().items.get_mut(id) {
            entry.item = updated;
        }
        if close_popup {
            close_everywhere(cx, id.into(), PopupCloseReason::Updated);
        }
        tracing::debug!("updated");
        redraw_everywhere(cx);
    }

    /// Hides or shows one of this extension's items in every window.
    pub fn set_item_hidden(&self, cx: &mut App, id: &str, hidden: bool) {
        let _group = tracing::info_span!("item-update", extension = self.name, id).entered();
        if self.own_item(cx, id).is_none() {
            return;
        }
        if let Some(entry) = cx.global_mut::<ItemRegistry>().items.get_mut(id) {
            entry.hidden = hidden;
        }
        tracing::debug!(hidden, "visibility changed");
        if hidden {
            close_everywhere(cx, id.into(), PopupCloseReason::Hidden);
        }
        redraw_everywhere(cx);
    }

    fn own_item(&self, cx: &App, id: &str) -> Option<Item> {
        let entry = cx
            .try_global::<ItemRegistry>()
            .and_then(|registry| registry.items.get(id))
            .filter(|entry| entry.owner == self.name);
        if entry.is_none() {
            tracing::info!("the extension has no item with this id");
        }
        entry.map(|entry| entry.item.clone())
    }
}

/// Closes the popups of the item `id` in every window, after the current update.
fn close_everywhere(cx: &mut App, id: String, reason: PopupCloseReason) {
    let key = ItemKey::Registered(id);
    for handle in cx.windows() {
        let Some(surface) = item_window(cx, handle.window_id()).and_then(|items| {
            items
                .read(cx)
                .popup
                .as_ref()
                .filter(|popup| popup.id == key)
                .map(|popup| popup.surface.clone())
        }) else {
            continue;
        };
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    if popup_surface_matches(cx, handle.window_id(), &surface) {
                        close_popup(window, cx, reason);
                    }
                })
                .ok(); // The window may have closed before the deferred update.
        });
    }
}

/// Redraws the bars of every window, as a side bar change does.
pub(crate) fn redraw_everywhere(cx: &mut App) {
    if let Some(registry) = cx.try_global::<ItemRegistry>() {
        let hidden: Vec<_> = registry
            .items
            .values()
            .filter_map(|entry| {
                let content = entry.item.shell_content.as_ref()?;
                (!(content.visible)(cx)).then(|| ItemKey::Registered(entry.item.id.clone()))
            })
            .collect();
        if !hidden.is_empty() {
            let windows: Vec<_> = cx
                .try_global::<Registry>()
                .map(|registry| {
                    registry
                        .windows
                        .values()
                        .filter_map(|record| record.items.upgrade())
                        .collect()
                })
                .unwrap_or_default();
            for items in windows {
                items.update(cx, |items, _| {
                    for key in &hidden {
                        items.items.remove(key);
                    }
                });
            }
        }
    }
    cx.defer(|cx| {
        for window in cx.windows() {
            window
                .update(cx, |_, window, cx| notify_items(window, cx))
                .ok(); // The window may have closed before the deferred update.
        }
    });
}

fn notify_items(window: &Window, cx: &App) {
    if let Some(items) = item_window(cx, window.window_handle().window_id()) {
        side_bars::wake_entity(window, items.downgrade());
    }
}

/// The items shown in `bar`, a lower order first and ties by id.
fn shown(cx: &App, bar: Bar) -> Vec<(String, Item)> {
    let Some(registry) = cx.try_global::<ItemRegistry>() else {
        return Vec::new();
    };
    if !side_bars::config(cx).includes(bar.region()) {
        return Vec::new();
    }
    let extensions = &cx.global::<Registry>().extensions;
    let mut items: Vec<_> = registry
        .items
        .values()
        .filter(|entry| {
            entry.item.bar == bar
                && !entry.hidden
                && match &entry.item.shell_content {
                    Some(content) => (content.visible)(cx),
                    None => extensions.contains_key(&entry.owner),
                }
        })
        .map(|entry| (entry.owner.clone(), entry.item.clone()))
        .collect();
    items.sort_by(|(_, a), (_, b)| (a.order, &a.id).cmp(&(b.order, &b.id)));
    items
}

fn shown_item(cx: &App, id: &ItemKey) -> Option<(String, Item)> {
    shown_item_in(cx, selected_window(cx), id)
}

/// What an item is known by: a registered bar item by its id, a page's item
/// by its page, its claim, its bar, and its id. Ids are opaque.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum ItemKey {
    Registered(String),
    Page {
        page: String,
        claim: u64,
        title: bool,
        id: String,
    },
}

impl ItemKey {
    /// The key of the item's control focus among the window's bar controls.
    fn control(&self) -> String {
        match self {
            Self::Registered(id) => control_id(id),
            Self::Page {
                page,
                claim,
                title,
                id,
            } => format!("{}{claim}:{title}:{id}", page_control_prefix(page)),
        }
    }
}

/// The prefix of a page's item controls, unambiguous for any page id.
fn page_control_prefix(page: &str) -> String {
    format!("yard-page-item:{}:{page}:", page.len())
}

/// The item shown under `key`: a registered bar item, or an item of the
/// current claim of the page showing in `window`.
fn shown_item_in(cx: &App, window: Option<WindowId>, key: &ItemKey) -> Option<(String, Item)> {
    match key {
        ItemKey::Page {
            page,
            claim,
            title,
            id,
        } => pages::claimed_item(cx, window?, page, *claim, *title, id),
        ItemKey::Registered(id) => cx
            .try_global::<ItemRegistry>()
            .and_then(|registry| registry.items.get(id))
            .and_then(|entry| {
                if let Bar::Tabs(node) = &entry.item.bar {
                    let state = session_window_state(cx, window?)?;
                    let state = state.borrow();
                    let target = runtime_id(cx, node)?;
                    let tree = state.tree.borrow();
                    if node_of(tree.current(), &target)?.component.as_str() != "yard.tabs" {
                        return None;
                    }
                    find_in_drawn(cx.global::<Registry>(), &state, cx, |current| {
                        (current == &target).then_some(())
                    })?;
                }
                shown(cx, entry.item.bar.clone())
                    .into_iter()
                    .find(|(_, item)| &item.id == id)
            }),
    }
}

/// Forgets the bounds and focus handles of every item of `page`'s claims in
/// the window.
pub(super) fn forget_page_items(cx: &mut App, window: WindowId, page: &str) {
    if let Some(items) = item_window(cx, window) {
        items.update(cx, |items, _| {
            items.items.retain(
                |key, _| !matches!(key, ItemKey::Page { page: owner, .. } if owner == page),
            );
        });
    }
    side_bars::forget_controls(cx, window, &page_control_prefix(page));
}

fn control_id(id: &str) -> String {
    format!("yard-item-{id}")
}

/// Whether the item can take the focus in the window: shown and not fully clipped.
fn focusable(cx: &App, window: WindowId, id: &ItemKey) -> bool {
    shown_item_in(cx, Some(window), id).is_some()
        && side_bars::control_clipped(cx, window, &id.control()) == Some(false)
}

/// Whether `handle` can take the focus: it is not the handle of an item that cannot.
fn may_focus(cx: &App, window: WindowId, handle: &FocusHandle) -> bool {
    if side_bars::handle_clipped(cx, window, handle) {
        return false;
    }
    let Some(registry) = cx.try_global::<ItemRegistry>() else {
        return true;
    };
    registry.items.keys().all(|id| {
        side_bars::control_handle(cx, window, &control_id(id)).as_ref() != Some(handle)
            || focusable(cx, window, &ItemKey::Registered(id.clone()))
    })
}

pub(super) fn in_activity_bar(cx: &App) -> bool {
    [End::Top, End::Bottom]
        .into_iter()
        .any(|end| !shown(cx, Bar::Activity(end)).is_empty())
}

pub(super) fn item_window(cx: &App, window: WindowId) -> Option<Entity<ItemWindow>> {
    cx.try_global::<Registry>()?
        .windows
        .get(&window)?
        .items
        .upgrade()
}

fn popup_surface_matches(cx: &App, window: WindowId, surface: &FocusHandle) -> bool {
    item_window(cx, window).is_some_and(|items| {
        items
            .read(cx)
            .popup
            .as_ref()
            .is_some_and(|popup| popup.surface == *surface)
    })
}

fn open_popup(cx: &App, window: &Window) -> Option<(ItemKey, String)> {
    let items = item_window(cx, window.window_handle().window_id())?;
    let open = items.read(cx).popup.as_ref()?;
    Some((open.id.clone(), open.owner.clone()))
}

/// The elements of a page's items, in their order, keyed under `prefix`.
pub(super) fn zone_elements(
    cx: &mut App,
    page: &str,
    claim: u64,
    title: bool,
    items: Vec<Item>,
) -> Vec<yard_ui::BarItem> {
    items
        .into_iter()
        .map(|item| {
            let key = ItemKey::Page {
                page: page.into(),
                claim,
                title,
                id: item.id.clone(),
            };
            element(item, key, cx)
        })
        .collect()
}

/// The elements of the items shown in `bar`, for the current window.
pub(super) fn elements(cx: &mut App, bar: Bar) -> Vec<yard_ui::BarItem> {
    shown(cx, bar)
        .into_iter()
        .map(|(_, item)| {
            let key = ItemKey::Registered(item.id.clone());
            element(item, key, cx)
        })
        .collect()
}

fn element(item: Item, key: ItemKey, cx: &mut App) -> yard_ui::BarItem {
    let window_id = selected_window(cx).expect("items are rendered in a shell window");
    let selector = control_id(&item.id);
    tracing::trace!(id = item.id, "rendering item");
    let focus = side_bars::control_focus(cx, &key.control());
    let (open, offered_width, truncated) =
        item_window(cx, window_id).map_or((false, None, false), |items| {
            let items = items.read(cx);
            let open = items.popup.as_ref().is_some_and(|popup| popup.id == key);
            let layout = items.items.get(&key);
            (
                open,
                layout.and_then(|layout| layout.offered_width),
                layout.is_some_and(|layout| layout.truncated),
            )
        });
    let tabs = matches!(item.bar, Bar::Tabs(_));
    // Match the default Wide new-item button: Small glyph, Base04
    // horizontal padding, and the default button height.
    let control_size = if tabs {
        yard_ui::IconSize::Small.rems() + yard_ui::Space::S4.rems(cx) * 2.
    } else {
        rems(1.5)
    };
    let activity = matches!(item.bar, Bar::Activity(_));
    let text = item.text.clone().filter(|_| !activity);
    let name = item.name();
    let content = item.shell_content;
    let dynamic = content.is_some();
    let has_own_tooltip = item.tooltip.is_some();
    let name = content.as_ref().map_or(name, |content| (content.name)(cx));
    let tooltip = if open {
        None
    } else if content.is_some() {
        Some(name.clone())
    } else {
        item.tooltip.or_else(|| text.clone().filter(|_| truncated))
    };
    let has_text = text.is_some() || content.is_some();
    let popup = matches!(item.click, Some(Click(ClickKind::Popup(_))));
    // A fully clipped item leaves the tab order until it shows again.
    let enabled = !focus.clipped.get();
    let id = key;
    let measured = focus.clone();
    let element = yard_ui::h_flex()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .h(if tabs {
            yard_ui::ButtonSize::Default.rems()
        } else {
            control_size
        })
        .when(!has_text, |element| element.w(control_size))
        .when(has_text, |element| {
            if tabs {
                element.px(yard_ui::Space::S4.rems(cx))
            } else if dynamic {
                element.px(yard_ui::Space::S6.rems(cx))
            } else {
                element.px(rems(0.375))
            }
        })
        .flex_none()
        .justify_center()
        .gap(if tabs {
            yard_ui::Space::S4.rems(cx)
        } else {
            rems(0.25)
        })
        .role(Role::Button)
        .aria_label(name.clone())
        .when(popup, |element| element.aria_expanded(open))
        .when_some(tooltip, |element, tooltip| {
            element.tooltip(yard_ui::Tooltip::text(tooltip))
        })
        .rounded_sm()
        .when(yard_ui::forced_colors_active(cx), |e| {
            e.text_color(yard_ui::color(if open { "border_selected" } else { "text" }, cx).unwrap())
        })
        .when(open, |element| {
            element.when_some(
                yard_ui::color("ghost_element_selected", cx),
                |element, color| element.bg(color),
            )
        })
        .when_some(
            yard_ui::color("ghost_element_hover", cx),
            |element, color| {
                element.hover(|style| {
                    let style = style.bg(color);
                    if yard_ui::forced_colors_active(cx) {
                        style
                            .text_color(yard_ui::color("border_selected", cx).unwrap())
                            .border_1()
                            .border_color(yard_ui::color("border_selected", cx).unwrap())
                    } else {
                        style
                    }
                })
            },
        )
        .relative()
        .child(
            canvas(
                {
                    let id = id.clone();
                    move |bounds, window, cx| {
                        let clipped = side_bars::fully_clipped(bounds, window);
                        let was_clipped = measured.clipped.replace(clipped);
                        let window_id = window.window_handle().window_id();
                        // An open popup reads these bounds in this frame's prepaint.
                        let mask = window.content_mask().bounds;
                        let hit_bounds = bounds.intersect(&mask);
                        let Some(items) = item_window(cx, window_id) else {
                            return;
                        };
                        let width_changed = items.update(cx, |items, _| {
                            let offered = dynamic.then(|| {
                                // The right group's trailing edge is fixed by the
                                // bar. Reserve the space its neighbors took first.
                                let available_start = items
                                    .items
                                    .iter()
                                    .filter(|(other, layout)| {
                                        let hit = layout.hit_bounds;
                                        *other != &id
                                            && hit.size.width > Pixels::ZERO
                                            && hit.top() <= bounds.center().y
                                            && hit.bottom() >= bounds.center().y
                                            && hit.center().x < bounds.center().x
                                    })
                                    .fold(mask.left(), |start, (_, layout)| {
                                        start.max(layout.hit_bounds.right())
                                    });
                                (bounds.right().min(mask.right()) - available_start)
                                    .max(Pixels::ZERO)
                            });
                            let layout = items.items.entry(id.clone()).or_default();
                            layout.bounds = bounds;
                            layout.hit_bounds = hit_bounds;
                            let mut width_changed = false;
                            if let Some(offered) = offered {
                                let previous = layout.offered_width;
                                if !clipped
                                    && (previous.is_some() || offered < bounds.size.width)
                                    && previous.is_none_or(|width| {
                                        (width - offered).abs() > window.rem_size() / 32.
                                    })
                                {
                                    layout.offered_width = Some(offered);
                                    width_changed = true;
                                }
                            }
                            width_changed
                        });
                        if was_clipped != clipped || width_changed {
                            // The tab order follows the clipping at the next frame.
                            side_bars::wake_entity(window, items.downgrade());
                        }
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .children(item.icon.filter(|_| content.is_none()).map(|icon| {
            Icon::new(icon).size(if tabs {
                yard_ui::IconSize::Small
            } else {
                yard_ui::IconSize::default()
            })
        }))
        .children(text.map(|text| {
            let id = id.clone();
            div()
                .relative()
                .max_w(rems(MAX_LABEL_REMS))
                .min_w_0()
                .child(
                    yard_ui::Label::new(text)
                        .id(format!("bar-item-text:{id:?}"))
                        .size(yard_ui::LabelSize::Small)
                        .truncate(),
                )
                .child(
                    canvas(
                        move |bounds, window, cx| {
                            let limit = window
                                .pixel_snap(rems(MAX_LABEL_REMS).to_pixels(window.rem_size()));
                            let truncated = bounds.size.width >= limit;
                            let window_id = window.window_handle().window_id();
                            let Some(items) = item_window(cx, window_id) else {
                                return;
                            };
                            let was_truncated = items.update(cx, |items, _| {
                                let layout = items.items.entry(id.clone()).or_default();
                                std::mem::replace(&mut layout.truncated, truncated)
                            });
                            if !has_own_tooltip && !open && was_truncated != truncated {
                                side_bars::wake_entity(window, items.downgrade());
                            }
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0()
                    .size_full(),
                )
        }))
        .cursor_pointer()
        .when(cfg!(target_os = "windows") && !tabs, |element| {
            element.occlude()
        })
        .on_mouse_down(gpui::MouseButton::Left, {
            let handle = focus.handle.clone();
            move |_, window, cx| {
                if !window.default_prevented() {
                    handle.focus(window, cx);
                    window.prevent_default();
                }
                cx.stop_propagation();
            }
        })
        .on_click({
            let id = id.clone();
            move |_, window, cx| click(&id, window, cx)
        })
        .when(open, |element| element.key_context("ItemPopup"))
        .on_action(|_: &CloseItemPopup, window, cx| {
            close_popup(window, cx, PopupCloseReason::Escape)
        })
        .on_action({
            let id = id.clone();
            move |_: &FocusUp, window, cx| direction(LayoutAction::FocusUp, &id, window, cx)
        })
        .on_action({
            let id = id.clone();
            move |_: &FocusDown, window, cx| direction(LayoutAction::FocusDown, &id, window, cx)
        })
        .on_action({
            let id = id.clone();
            move |_: &FocusLeft, window, cx| direction(LayoutAction::FocusLeft, &id, window, cx)
        })
        .on_action({
            let id = id.clone();
            move |_: &FocusRight, window, cx| direction(LayoutAction::FocusRight, &id, window, cx)
        });
    let element = element.when_some(content, |element, content| {
        element
            .capture_key_down({
                let id = id.clone();
                let handle = focus.handle.clone();
                let activates = content.activates;
                move |event, window, cx| {
                    if handle.is_focused(window) && activates(event) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            click(&id, window, cx);
                        }
                    }
                }
            })
            .child((content.render)(
                focus.handle.clone(),
                open,
                name,
                offered_width,
            ))
    });
    yard_ui::BarItem::new(element, focus.handle.clone())
        .enabled(enabled)
        .record_accessibility(tabs)
}

fn click(id: &ItemKey, window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    let Some((owner, item)) = shown_item(cx, id) else {
        return;
    };
    // A fully clipped item does nothing, even if it kept the focus.
    if !focusable(cx, window.window_handle().window_id(), id) {
        return;
    }
    let name = item.id.clone();
    match item.click.map(|click| click.0) {
        Some(ClickKind::Action(action)) => {
            let _group = tracing::info_span!("item-click", extension = owner, id = name).entered();
            tracing::debug!(action = action.name(), "dispatching");
            let focus =
                side_bars::control_handle(cx, window.window_handle().window_id(), &id.control());
            match focus {
                Some(focus) => focus.dispatch_action(action.as_ref(), window, cx),
                None => window.dispatch_action(action.boxed_clone(), cx),
            }
        }
        Some(ClickKind::Popup(factory)) => {
            if open_popup(cx, window).is_some_and(|(open, _)| &open == id) {
                close_popup(window, cx, PopupCloseReason::ItemClicked);
            } else {
                show_popup(id, name, owner, factory, false, window, cx);
            }
        }
        None => {}
    }
}

fn show_popup(
    id: &ItemKey,
    name: String,
    owner: String,
    factory: PopupFactory,
    restore_previous: bool,
    window: &mut Window,
    cx: &mut App,
) {
    yard_ui::close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    let before = yard_ui::window_overlay_origin(window, cx);
    let surface = cx.focus_handle();
    yard_ui::set_window_overlay(
        window,
        cx,
        yard_ui::WindowOverlay {
            owner: "bar-item",
            pending: true,
            origin: before.clone(),
            focus: vec![surface.clone()],
            render: Some(yard_ui::OverlayFrame {
                draw: None,
                on_loss: popup_focus_lost,
            }),
            close: Rc::new(|window, cx, reason| {
                close_popup(window, cx, PopupCloseReason::Overlay(reason))
            }),
        },
    );
    let _group =
        tracing::info_span!("item-popup", extension = owner, id = name, open = true).entered();
    let target = surface.clone();
    let on_dismiss: OnDismiss = Rc::new(move |window, cx| {
        if popup_surface_matches(cx, window.window_handle().window_id(), &target) {
            close_popup(window, cx, PopupCloseReason::DismissedByView);
        }
    });
    let focused_before = window.focused(cx);
    let view = (factory(window, cx).0)(window, cx, on_dismiss);
    if !yard_ui::finish_window_overlay(window, cx, &surface) {
        return;
    }
    // A factory may focus a control of its own; otherwise the view takes the focus.
    if window.focused(cx) == focused_before {
        view.focus.focus(window, cx);
    }
    let Some(items) = item_window(cx, window.window_handle().window_id()) else {
        return;
    };
    items.update(cx, |items, _| {
        items.popup = Some(OpenPopup {
            id: id.clone(),
            name,
            owner,
            view,
            surface,
            restore_previous,
            previous: before.map(|focus| focus.downgrade()),
        });
    });
    tracing::debug!("opened");
    side_bars::wake_entity(window, items.downgrade());
    window.refresh();
}

fn popup_focus_lost(reason: OverlayCloseReason, window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let Some(popup_id) = item_window(cx, window_id)
        .and_then(|items| items.read(cx).popup.as_ref().map(|p| p.id.clone()))
    else {
        return;
    };
    if reason == OverlayCloseReason::NoRoom {
        let _scope = window_scope(window, cx);
        let reason = if popup_item(cx, &popup_id).is_some() {
            PopupCloseReason::NoRoom
        } else {
            PopupCloseReason::ItemNoLongerShown
        };
        close_popup(window, cx, reason);
    } else if !side_bars::control_handle(cx, window_id, &popup_id.control())
        .is_some_and(|item| item.is_focused(window))
    {
        close_popup(window, cx, PopupCloseReason::FocusLeft);
    }
}

/// Closes the window's open popup, if any.
pub(super) fn close_popup(window: &mut Window, cx: &mut App, reason: PopupCloseReason) {
    let _scope = window_scope(window, cx);
    let window_id = window.window_handle().window_id();
    let Some(popup) = item_window(cx, window_id)
        .and_then(|items| items.update(cx, |items, _| items.popup.take()))
    else {
        return;
    };
    yard_ui::clear_window_overlay(window, cx, "bar-item");
    let _group = tracing::info_span!(
        "item-popup",
        extension = popup.owner,
        id = popup.name,
        open = false
    )
    .entered();
    // The focus comes back only from inside the popup or from its own item,
    // never under a modal. A fully clipped item counts as gone.
    let item = side_bars::control_handle(cx, window_id, &popup.id.control());
    let on_item = item.as_ref().is_some_and(|item| item.is_focused(window));
    let target = (reason.restores_focus()
        && yard_ui::may_restore_overlay_focus(
            std::iter::once(&popup.surface).chain(item.as_ref()),
            window,
            cx,
        )
        && !has_modal(window, cx))
    .then(|| {
        if !popup.restore_previous && focusable(cx, window_id, &popup.id) {
            item.clone()
        } else {
            popup
                .previous
                .as_ref()
                .and_then(WeakFocusHandle::upgrade)
                .filter(|previous| may_focus(cx, window_id, previous))
        }
    })
    .flatten();
    if target.is_none() && on_item && !focusable(cx, window_id, &popup.id) {
        // Never leave the focus on a clipped or hidden item.
        window.blur(cx);
    }
    let surface = popup.surface.clone();
    drop(popup);
    if let Some(target) = target {
        // A later focus move in the same update takes precedence.
        let before = window.focused(cx);
        window.defer(cx, move |window, cx| {
            let unmoved = window.focused(cx).is_none_or(|focused| {
                surface.contains(&focused, window)
                    || Some(&focused) == item.as_ref()
                    || Some(&focused) == before.as_ref()
            });
            if unmoved
                && !has_modal(window, cx)
                && target.is_rendered(window)
                && may_focus(cx, window_id, &target)
            {
                target.focus(window, cx);
            } else if item
                .as_ref()
                .is_some_and(|item| item.is_focused(window) && !may_focus(cx, window_id, item))
            {
                window.blur(cx);
            }
        });
    }
    tracing::debug!(reason = reason.as_str(), "closed");
    notify_items(window, cx);
    window.refresh();
}

fn popup_item(cx: &App, id: &ItemKey) -> Option<(Item, bool)> {
    if let ItemKey::Registered(name) = id
        && let Some((_, item)) = shell_item(cx, name)
    {
        return Some((item, true));
    }
    shown_item(cx, id).map(|(_, item)| (item, false))
}

pub(super) fn popup(window: &Window, cx: &App) -> Option<AnyElement> {
    let window_id = window.window_handle().window_id();
    let (id, has_layout, view, surface_focus) = {
        let items = item_window(cx, window_id)?;
        let items = items.read(cx);
        let open = items.popup.as_ref()?;
        (
            open.id.clone(),
            items.items.contains_key(&open.id),
            open.view.view.clone(),
            open.surface.clone(),
        )
    };
    let (item, detached) = popup_item(cx, &id)?;
    if !detached && !has_layout {
        return None;
    }
    let fallback_anchor = detached && !focusable(cx, window_id, &id);
    let viewport = window.viewport_size();
    let margin = window.rem_size() / 2.;
    if viewport.width <= margin * 2. || viewport.height <= margin * 2. {
        return None;
    }
    let selector = format!("yard-popup-{}", item.id);
    tracing::trace!(id = item.id, "rendering popup");
    let surface = div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .track_focus(&surface_focus)
        .max_w((viewport.width - margin * 2.).max(Pixels::ZERO))
        .max_h((viewport.height - margin * 2.).max(Pixels::ZERO))
        .overflow_scroll()
        .occlude()
        .key_context("ItemPopup")
        .on_action(|_: &CloseItemPopup, window, cx| {
            close_popup(window, cx, PopupCloseReason::Escape)
        })
        .on_mouse_down_out({
            let id = id.clone();
            move |event, window, cx| {
                // A press on the item closes the popup with the item's click. A
                // press elsewhere acts as usual, and closes the popup.
                let hittable = item_window(cx, window_id).is_some_and(|items| {
                    items.read(cx).items.get(&id).is_some_and(|layout| {
                        let bounds = layout.hit_bounds;
                        bounds.size.width > Pixels::ZERO
                            && bounds.size.height > Pixels::ZERO
                            && bounds.contains(&event.position)
                    })
                });
                if !(if detached {
                    hittable && shown_item_in(cx, Some(window_id), &id).is_some()
                } else {
                    item_bounds(cx, window_id, &id)
                        .is_some_and(|item| item.contains(&event.position))
                }) {
                    close_popup(window, cx, PopupCloseReason::ClickOutside);
                }
            }
        })
        .child(view);
    Some(
        deferred(PopupPlacement {
            id,
            window: window_id,
            bar: item.bar,
            margin,
            fallback_anchor,
            child: surface.into_any_element(),
        })
        .with_priority(1)
        .into_any_element(),
    )
}

fn shell_item(cx: &App, id: &str) -> Option<(String, Item)> {
    let entry = cx.try_global::<ItemRegistry>()?.items.get(id)?;
    entry.item.shell_content.as_ref()?;
    Some((entry.owner.clone(), entry.item.clone()))
}

#[allow(
    dead_code,
    reason = "used by the shell background jobs command under review"
)]
pub(crate) fn show_shell_popup(name: &str, window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    let id = ItemKey::Registered(name.into());
    if has_modal(window, cx) || shell_popup_open(name, window, cx) {
        return;
    }
    if let Some((
        owner,
        Item {
            click: Some(Click(ClickKind::Popup(factory))),
            ..
        },
    )) = shell_item(cx, name)
    {
        show_popup(&id, name.into(), owner, factory, true, window, cx);
    }
}

pub(crate) fn shell_popup_open(name: &str, window: &Window, cx: &App) -> bool {
    matches!(open_popup(cx, window), Some((ItemKey::Registered(id), owner))
        if id == name && owner == "yard")
}

fn item_bounds(cx: &App, window: WindowId, id: &ItemKey) -> Option<Bounds<Pixels>> {
    let items = item_window(cx, window)?;
    items.read(cx).items.get(id).map(|layout| layout.bounds)
}

/// Places its child next to an item, inside the window less a margin. It reads
/// the item's bounds in its own prepaint, after the item wrote them this frame.
struct PopupPlacement {
    id: ItemKey,
    window: WindowId,
    bar: Bar,
    margin: Pixels,
    fallback_anchor: bool,
    child: AnyElement,
}

impl Element for PopupPlacement {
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
        bounds: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.layout_bounds(*child).size;
        let viewport = window.viewport_size();
        let item = if self.fallback_anchor {
            Bounds::new(
                point(
                    viewport.width - self.margin,
                    viewport.height - yard_ui::Space::S32.px(window, cx),
                ),
                Size::default(),
            )
        } else {
            item_bounds(cx, self.window, &self.id).unwrap_or_default()
        };
        let origin = self.bar.popup_origin(item, size, viewport, self.margin);
        let offset = origin - bounds.origin;
        window.with_element_offset(point(offset.x.round(), offset.y.round()), |window| {
            self.child.prepaint(window, cx)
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

fn direction(action: LayoutAction, id: &ItemKey, window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    let _group = tracing::info_span!(
        "layout-action",
        action = action.name(),
        node = "none",
        item = ?id
    )
    .entered();
    let bounds = item_bounds(cx, window.window_handle().window_id(), id);
    let Some(bounds) = bounds else {
        tracing::info!(reason = "no bounds for the focused item", "refused");
        return;
    };
    if pages::refuses_layout_actions(window, cx) {
        return;
    }
    focus_from_bounds(action, bounds, window, cx);
}

/// The focus handle of the item drawn at `point` that can take the focus, if any.
pub(super) fn item_at(cx: &App, window: &Window, point: Point<Pixels>) -> Option<FocusHandle> {
    let window_id = window.window_handle().window_id();
    let candidates: Vec<_> = item_window(cx, window_id)?
        .read(cx)
        .items
        .iter()
        .filter(|(_, layout)| layout.bounds.contains(&point))
        .map(|(id, _)| id.clone())
        .collect();
    let id = candidates
        .into_iter()
        .find(|id| focusable(cx, window_id, id))?;
    side_bars::control_handle(cx, window_id, &id.control())
}

pub(super) fn window_activation_changed(window: &mut Window, cx: &mut App) {
    let callbacks: Vec<_> = cx
        .try_global::<ItemRegistry>()
        .into_iter()
        .flat_map(|registry| registry.items.values())
        .filter_map(|entry| Some(entry.item.shell_content.as_ref()?.activation_changed))
        .collect();
    for callback in callbacks {
        callback(window, cx);
    }
}
