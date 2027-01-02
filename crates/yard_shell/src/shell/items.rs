use super::*;
use gpui::{AnyView, ManagedView, WeakFocusHandle, WindowId, point, rems};
use yard_ui::{
    FactoryOverlay, Icon, IconId, OnPopoverDismiss, OverlayCloseReason, PopoverContent,
    PopoverSpec, PopupAlign, PopupAnchor, PopupPlacement, PopupSide,
};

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
    fn popup_placement(&self, margin: Pixels) -> PopupPlacement {
        let aligned = |side| match side {
            Side::Left => PopupAlign::Start,
            Side::Center => PopupAlign::Center,
            Side::Right => PopupAlign::End,
        };
        let (side, align, keep_edge) = match self {
            Self::Title(side) => (PopupSide::Below, aligned(*side), false),
            // Keep the item edge when it fits in the window, including
            // the tab bar end slot, whose inset is smaller than a popup margin.
            Self::Tabs(_) => (PopupSide::Below, PopupAlign::End, true),
            Self::Status(side) => (PopupSide::Above, aligned(*side), false),
            Self::Activity(end) => (
                PopupSide::Beside,
                match end {
                    End::Top => PopupAlign::Start,
                    End::Bottom => PopupAlign::End,
                },
                false,
            ),
        };
        PopupPlacement {
            side,
            align,
            margin,
            gap: Pixels::ZERO,
            keep_edge,
            round: true,
        }
    }
}

type PopupFactory = Rc<dyn Fn(&mut Window, &mut App) -> PopupView>;
type ShowPopup = Box<dyn FnOnce(&mut Window, &mut App, OnPopoverDismiss) -> PopoverContent>;

/// The view of an item's popup: an entity that takes the focus and closes
/// itself with `DismissEvent`, made with `.into()`.
pub struct PopupView(ShowPopup);

impl<V: ManagedView> From<Entity<V>> for PopupView {
    fn from(view: Entity<V>) -> Self {
        Self(Box::new(move |window, cx, on_dismiss| {
            yard_ui::popover_content(view, window, cx, on_dismiss)
        }))
    }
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
    view: Option<ItemViewBuilder>,
    fit_bar: bool,
}

type ItemViewBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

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
            view: None,
            fit_bar: false,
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

    /// Draws this view in place of the icon and the text, one for each window.
    pub fn view(mut self, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.view = Some(Rc::new(build));
        self
    }

    pub(crate) fn fit_bar(mut self) -> Self {
        self.fit_bar = true;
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
        } else if self.view.is_some() && self.text.is_none() && self.tooltip.is_none() {
            Some("an item with a view needs a text or a tooltip")
        } else if self.view.is_none() && self.icon.is_none() && self.text.is_none() {
            Some("an item needs an icon or a text")
        } else {
            None
        }
    }

    /// Its text, else its tooltip, else its id.
    pub(super) fn name(&self) -> SharedString {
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
            && self.fit_bar == other.fit_bar
            && match (&self.view, &other.view) {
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
    /// Tracked on the popup's surface: its subtree is everything the popup draws.
    surface: FocusHandle,
    restore_previous: bool,
    /// What had the focus before the popup opened.
    previous: Option<WeakFocusHandle>,
}

#[derive(Default)]
struct ItemState {
    bounds: Bounds<Pixels>,
    hit_bounds: Bounds<Pixels>,
    offered_width: Option<Pixels>,
    truncated: bool,
    view: Option<(ItemViewBuilder, AnyView)>,
}

#[derive(Default)]
pub(super) struct ItemWindow {
    popup: Option<OpenPopup>,
    items: BTreeMap<ItemKey, ItemState>,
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

    fn from_overlay(reason: OverlayCloseReason, item_present: bool) -> Self {
        match reason {
            OverlayCloseReason::Outside => Self::ClickOutside,
            OverlayCloseReason::Dismiss => Self::DismissedByView,
            OverlayCloseReason::Escape => Self::Escape,
            OverlayCloseReason::FocusOut => Self::FocusLeft,
            OverlayCloseReason::Toggle => Self::ItemClicked,
            OverlayCloseReason::Modal => Self::ModalOpened,
            OverlayCloseReason::TriggerRemoved => Self::ItemNoLongerShown,
            OverlayCloseReason::NoRoom if item_present => Self::NoRoom,
            OverlayCloseReason::NoRoom => Self::ItemNoLongerShown,
            other => Self::Overlay(other),
        }
    }

    fn overlay_reason(self) -> OverlayCloseReason {
        match self {
            Self::Overlay(reason) => reason,
            Self::Escape => OverlayCloseReason::Escape,
            Self::ItemClicked => OverlayCloseReason::Toggle,
            Self::DismissedByView => OverlayCloseReason::Dismiss,
            Self::ModalOpened => OverlayCloseReason::Modal,
            Self::ItemNoLongerShown | Self::RegisteredAgain | Self::Updated | Self::Hidden => {
                OverlayCloseReason::TriggerRemoved
            }
            Self::FocusLeft => OverlayCloseReason::FocusOut,
            Self::NoRoom => OverlayCloseReason::NoRoom,
            Self::ClickOutside => OverlayCloseReason::Outside,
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
            side,
            view = item.view.is_some()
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
            forget_view_everywhere(cx, &id);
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
        if matches!(updated.bar, Bar::Activity(_))
            || match (&current.view, &updated.view) {
                (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            }
        {
            forget_view_everywhere(cx, id);
        }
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
        // The shell's jobs command keeps its list open after clearing its anchor.
        if hidden && self.name != "yard" {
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
    close_matching(cx, reason, |popup, _| popup.id == key);
}

pub(super) fn user_visibility_changed(cx: &mut App) {
    close_matching(cx, PopupCloseReason::Hidden, |popup, cx| {
        // A command can open the jobs list without a visible item.
        let ItemKey::Registered(id) = &popup.id else {
            return false;
        };
        !popup.restore_previous
            && item_menu::hidden(cx).contains(id)
            && cx
                .global::<ItemRegistry>()
                .items
                .get(id)
                .is_some_and(|entry| matches!(entry.item.bar, Bar::Status(_)))
    });
    redraw_everywhere(cx);
}

fn close_matching(
    cx: &mut App,
    reason: PopupCloseReason,
    matches: impl Fn(&OpenPopup, &App) -> bool,
) {
    for handle in cx.windows() {
        let Some(surface) = item_window(cx, handle.window_id()).and_then(|items| {
            items
                .read(cx)
                .popup
                .as_ref()
                .filter(|popup| matches(popup, cx))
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

/// The items offered by extensions, a lower order first and ties by id.
fn collect_items(cx: &App, bar: Bar, hidden: &[String]) -> Vec<(String, Item)> {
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
                && !hidden.contains(&entry.item.id)
                && (entry.owner == "yard" || extensions.contains_key(&entry.owner))
        })
        .map(|entry| (entry.owner.clone(), entry.item.clone()))
        .collect();
    items.sort_by(|(_, a), (_, b)| (a.order, &a.id).cmp(&(b.order, &b.id)));
    items
}

pub(super) fn status_items(cx: &App) -> impl Iterator<Item = Item> {
    [Side::Left, Side::Center, Side::Right]
        .into_iter()
        .flat_map(|side| collect_items(cx, Bar::Status(side), &[]))
        .map(|(_, item)| item)
}

fn shown(cx: &App, bar: Bar) -> Vec<(String, Item)> {
    let hidden = match bar {
        Bar::Status(_) => item_menu::hidden(cx),
        _ => &[],
    };
    collect_items(cx, bar, hidden)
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
    window: &mut Window,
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
            prepare_view(&item, &key, window, cx);
            element(item, key, cx)
        })
        .collect()
}

/// The elements of the items shown in `bar`, for the current window.
pub(super) fn elements(window: &mut Window, cx: &mut App, bar: Bar) -> Vec<yard_ui::BarItem> {
    shown(cx, bar)
        .into_iter()
        .map(|(_, item)| {
            let key = ItemKey::Registered(item.id.clone());
            prepare_view(&item, &key, window, cx);
            element(item, key, cx)
        })
        .collect()
}

struct ItemSizes {
    height: gpui::Rems,
    width: gpui::Rems,
    padding: gpui::Rems,
    gap: gpui::Rems,
    icon: yard_ui::IconSize,
}

struct ItemFrameState {
    has_text: bool,
    tooltip: Option<SharedString>,
    open: bool,
}

fn element(item: Item, key: ItemKey, cx: &mut App) -> yard_ui::BarItem {
    let window_id = selected_window(cx).expect("items are rendered in a shell window");
    tracing::trace!(id = item.id, "rendering item");
    let sizes = match item.bar {
        Bar::Tabs(_) => {
            // Match the default Wide new-item button: Small glyph, Base04
            // horizontal padding, and the default button height.
            let s4 = yard_ui::Space::S4.rems(cx);
            ItemSizes {
                height: yard_ui::ButtonSize::Default.rems(),
                width: yard_ui::IconSize::Small.rems() + s4 * 2.,
                padding: s4,
                gap: s4,
                icon: yard_ui::IconSize::Small,
            }
        }
        Bar::Title(_) | Bar::Status(_) | Bar::Activity(_) => ItemSizes {
            height: rems(1.5),
            width: rems(1.5),
            padding: if item.fit_bar {
                yard_ui::Space::S6.rems(cx)
            } else {
                rems(0.375)
            },
            gap: rems(0.25),
            icon: yard_ui::IconSize::default(),
        },
    };
    let focus = side_bars::control_focus(cx, &key.control());
    let (open, view, truncated) =
        item_window(cx, window_id).map_or((false, None, false), |items| {
            let items = items.read(cx);
            let open = items.popup.as_ref().is_some_and(|popup| popup.id == key);
            let layout = items.items.get(&key);
            (
                open,
                layout.and_then(|layout| layout.view.as_ref().map(|(_, view)| view.clone())),
                layout.is_some_and(|layout| layout.truncated),
            )
        });
    let activity = matches!(item.bar, Bar::Activity(_));
    let text = item.text.clone().filter(|_| !activity && view.is_none());
    let tooltip = if open {
        None
    } else if view.is_some() {
        item.tooltip.clone().or_else(|| item.text.clone())
    } else {
        item.tooltip
            .clone()
            .or_else(|| text.clone().filter(|_| truncated))
    };
    let state = ItemFrameState {
        has_text: text.is_some() || view.is_some(),
        tooltip,
        open,
    };
    // A fully clipped item leaves the tab order until it shows again.
    let enabled = !focus.clipped.get();
    let element = item_frame(&item, &key, &sizes, state, &focus, cx)
        .child(item_bounds_canvas(key.clone(), item.fit_bar, focus.clone()))
        .children(item_content(&item, key, &sizes, text, view, open));
    yard_ui::BarItem::new(element, focus.handle.clone()).enabled(enabled)
}

fn item_frame(
    item: &Item,
    id: &ItemKey,
    sizes: &ItemSizes,
    state: ItemFrameState,
    focus: &side_bars::BarControlFocus,
    cx: &App,
) -> Stateful<Div> {
    let selector = control_id(&item.id);
    let tabs = matches!(item.bar, Bar::Tabs(_));
    let popup = matches!(item.click, Some(Click(ClickKind::Popup(_))));
    let open = state.open;
    let element = yard_ui::h_flex()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .h(sizes.height)
        .when(!state.has_text, |element| element.w(sizes.width))
        .when(state.has_text, |element| element.px(sizes.padding))
        .flex_none()
        .justify_center()
        .gap(sizes.gap)
        .role(Role::Button)
        .aria_label(item.name())
        .when(popup, |element| element.aria_expanded(open))
        .when_some(state.tooltip, |element, tooltip| {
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
        .cursor_pointer()
        .when(cfg!(target_os = "windows") && !tabs, |element| {
            element.occlude()
        })
        .when(
            matches!(item.bar, Bar::Status(_)) && matches!(id, ItemKey::Registered(_)),
            |element| item_menu::attach(element, cx),
        )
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
    element.when(item.fit_bar, |element| {
        element.capture_key_down({
            let id = id.clone();
            let handle = focus.handle.clone();
            move |event, window, cx| {
                if handle.is_focused(window)
                    && !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        click(&id, window, cx);
                    }
                }
            }
        })
    })
}

fn item_bounds_canvas(
    id: ItemKey,
    dynamic: bool,
    measured: Rc<side_bars::BarControlFocus>,
) -> impl IntoElement {
    canvas(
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
                    (bounds.right().min(mask.right()) - available_start).max(Pixels::ZERO)
                });
                let layout = items.items.entry(id.clone()).or_default();
                layout.bounds = bounds;
                layout.hit_bounds = hit_bounds;
                let mut width_changed = false;
                if let Some(offered) = offered {
                    let previous = layout.offered_width;
                    if !clipped
                        && (previous.is_some() || offered < bounds.size.width)
                        && previous
                            .is_none_or(|width| (width - offered).abs() > window.rem_size() / 32.)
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
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn item_content(
    item: &Item,
    id: ItemKey,
    sizes: &ItemSizes,
    text: Option<SharedString>,
    view: Option<AnyView>,
    open: bool,
) -> Vec<gpui::AnyElement> {
    let mut children = Vec::new();
    if let Some(view) = view {
        children.push(
            div()
                .min_w_0()
                .max_h(sizes.width)
                .when(!item.fit_bar, |content| content.max_w(rems(MAX_LABEL_REMS)))
                .overflow_hidden()
                .child(view)
                .into_any_element(),
        );
        return children;
    }
    if let Some(icon) = item.icon.clone() {
        children.push(Icon::new(icon).size(sizes.icon).into_any_element());
    }
    if let Some(text) = text {
        let has_own_tooltip = item.tooltip.is_some();
        children.push(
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
                .into_any_element(),
        );
    }
    children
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
    let window_id = window.window_handle().window_id();
    yard_ui::close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    let before = yard_ui::window_overlay_origin(window, cx);
    let _group =
        tracing::info_span!("item-popup", extension = owner, id = name, open = true).entered();
    let (anchor_id, close_id, control) = (id.clone(), id.clone(), id.control());
    let selector = format!("yard-popup-{name}");
    let debug_id = selector.clone();
    let trace_id = name.clone();
    let Some(surface) = yard_ui::open_popover(
        PopoverSpec {
            id: selector.into(),
            trigger: None,
            factory_overlay: FactoryOverlay::Yield,
            origin: before.clone(),
            build: Box::new(move |window, cx, on_dismiss| {
                (factory(window, cx).0)(window, cx, on_dismiss)
            }),
            anchor: Rc::new(move |window, cx| {
                let (item, detached) = popup_item(cx, window_id, &anchor_id)?;
                let (viewport, margin) = (window.viewport_size(), window.rem_size() / 2.);
                if viewport.width <= margin * 2. || viewport.height <= margin * 2. {
                    return None;
                }
                let layout = item_window(cx, window_id)?.read(cx).items.get(&anchor_id);
                let (bounds, hit) = match (detached, layout) {
                    (false, None) => return None,
                    (true, _) if !focusable(cx, window_id, &anchor_id) => {
                        let fallback = Bounds::new(
                            point(
                                viewport.width - margin,
                                viewport.height - yard_ui::Space::S32.px(window, cx),
                            ),
                            Size::default(),
                        );
                        (fallback, Bounds::default())
                    }
                    (true, Some(layout)) => {
                        let hit = if shown_item_in(cx, Some(window_id), &anchor_id).is_some()
                            && layout.hit_bounds.size.width > Pixels::ZERO
                            && layout.hit_bounds.size.height > Pixels::ZERO
                        {
                            layout.hit_bounds
                        } else {
                            Bounds::default()
                        };
                        (layout.bounds, hit)
                    }
                    (true, None) => (Bounds::default(), Bounds::default()),
                    (false, Some(layout)) => (layout.bounds, layout.bounds),
                };
                Some(PopupAnchor {
                    bounds,
                    hit,
                    placement: item.bar.popup_placement(margin),
                })
            }),
            keep_focus_out: Rc::new(move |window, cx| {
                side_bars::control_handle(cx, window_id, &control)
                    .is_some_and(|item| item.is_focused(window))
            }),
            wrap_surface: Rc::new(move |surface, view, _, _, _| {
                tracing::trace!(id = trace_id, "rendering popup");
                let selector = debug_id.clone();
                surface
                    .debug_selector(move || selector.clone())
                    .overflow_scroll()
                    .key_context("ItemPopup")
                    .on_action(|_: &CloseItemPopup, window, cx| {
                        close_popup(window, cx, PopupCloseReason::Escape)
                    })
                    .child(view)
                    .into_any_element()
            }),
            on_close: Rc::new(move |reason, _, window, cx| {
                let reason = PopupCloseReason::from_overlay(
                    reason,
                    reason != OverlayCloseReason::NoRoom
                        || popup_item(cx, window_id, &close_id).is_some(),
                );
                close_popup(window, cx, reason);
            }),
        },
        window,
        cx,
    ) else {
        return;
    };
    let Some(items) = item_window(cx, window_id) else {
        return;
    };
    items.update(cx, |items, _| {
        items.popup = Some(OpenPopup {
            id: id.clone(),
            name,
            owner,
            surface,
            restore_previous,
            previous: before.map(|focus| focus.downgrade()),
        });
    });
    tracing::debug!("opened");
    side_bars::wake_entity(window, items.downgrade());
    window.refresh();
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
    yard_ui::close_popover(window, cx, &popup.surface, reason.overlay_reason());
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

fn popup_item(cx: &App, window_id: WindowId, id: &ItemKey) -> Option<(Item, bool)> {
    if let ItemKey::Registered(name) = id
        && let Some((_, item)) = shell_item(cx, name)
    {
        return Some((item, true));
    }
    shown_item_in(cx, Some(window_id), id).map(|(_, item)| (item, false))
}

fn shell_item(cx: &App, id: &str) -> Option<(String, Item)> {
    let entry = cx.try_global::<ItemRegistry>()?.items.get(id)?;
    if entry.owner != "yard" {
        return None;
    }
    Some((entry.owner.clone(), entry.item.clone()))
}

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

fn forget_view_everywhere(cx: &mut App, id: &str) {
    let key = ItemKey::Registered(id.into());
    let windows: Vec<_> = cx
        .global::<Registry>()
        .windows
        .values()
        .filter_map(|record| record.items.upgrade())
        .collect();
    for items in windows {
        items.update(cx, |items, _| {
            if let Some(item) = items.items.get_mut(&key) {
                item.view = None;
                item.offered_width = None;
            }
        });
    }
}

fn prepare_view(item: &Item, key: &ItemKey, window: &mut Window, cx: &mut App) {
    if matches!(item.bar, Bar::Activity(_)) {
        return;
    }
    let Some(builder) = &item.view else { return };
    let Some(items) = item_window(cx, window.window_handle().window_id()) else {
        return;
    };
    if items
        .read(cx)
        .items
        .get(key)
        .and_then(|item| item.view.as_ref())
        .is_some_and(|(previous, _)| Rc::ptr_eq(previous, builder))
    {
        return;
    }
    let view = builder(window, cx);
    tracing::debug!(id = item.id, "item view created");
    items.update(cx, |items, _| {
        items.items.entry(key.clone()).or_default().view = Some((builder.clone(), view));
    });
}

pub(crate) fn offered_width(id: &str, window: &Window, cx: &App) -> Option<Pixels> {
    item_window(cx, window.window_handle().window_id())?
        .read(cx)
        .items
        .get(&ItemKey::Registered(id.into()))?
        .offered_width
}

pub(crate) fn shell_item_hidden(cx: &App, id: &str) -> Option<bool> {
    let entry = cx.try_global::<ItemRegistry>()?.items.get(id)?;
    (entry.owner == "yard").then_some(entry.hidden)
}
