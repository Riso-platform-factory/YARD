use super::*;
use gpui::{WindowId, px};
use yard_ui::{Icon, IconId, IconName, IconSize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
/// The side bars accept views contributed by extensions.
pub enum SideBar {
    #[default]
    Left,
    Right,
}

impl SideBar {
    pub(super) const ALL: [Self; 2] = [Self::Left, Self::Right];

    fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    fn region(self) -> Region {
        match self {
            Self::Left => Region::LeftSideBar,
            Self::Right => Region::RightSideBar,
        }
    }

    fn contains_focus(self, window: &Window, cx: &App) -> bool {
        region_focus(
            cx,
            window.window_handle().window_id(),
            self.region() as usize,
        )
        .is_some_and(|region| region.contains_focused(window, cx))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// A region of the application window.
pub enum Region {
    TitleBar,
    ActivityBar,
    LeftSideBar,
    Body,
    RightSideBar,
    StatusBar,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
/// How a horizontal bar meets the open side bars.
pub enum Meet {
    #[default]
    Plain,
    Joined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Where the shell puts the view selectors for a side bar.
pub enum ViewIcons {
    ActivityBar,
    TitleBar,
}

#[derive(Clone, Copy, Debug)]
/// Window bar configuration shared by the application's windows.
pub struct Bars {
    pub(super) title: Meet,
    pub(super) status: Meet,
    icons: [ViewIcons; 2],
    excluded: u8,
    initially_open: [bool; 2],
}

impl Default for Bars {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Bars {
    pub const DEFAULT: Self = Self {
        title: Meet::Plain,
        status: Meet::Plain,
        icons: [ViewIcons::ActivityBar, ViewIcons::TitleBar],
        excluded: 0,
        initially_open: [false; 2],
    };

    pub fn title_bar(mut self, meet: Meet) -> Self {
        self.title = meet;
        self
    }

    pub fn status_bar(mut self, meet: Meet) -> Self {
        self.status = meet;
        self
    }

    pub fn view_icons(mut self, side: SideBar, place: ViewIcons) -> Self {
        self.icons[side as usize] = place;
        self
    }

    pub fn without(mut self, region: Region) -> Self {
        self.excluded |= 1 << region as u8;
        self
    }

    pub fn open_at_first(mut self, side: SideBar) -> Self {
        self.initially_open[side as usize] = true;
        self
    }

    pub(super) fn includes(self, region: Region) -> bool {
        self.excluded & (1 << region as u8) == 0
    }

    pub(crate) fn joined_title(self) -> bool {
        self.title == Meet::Joined
    }
}

type VisibleCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Describes a side bar view whose body is created on first use in each window.
#[derive(Clone)]
pub struct View {
    id: String,
    side: SideBar,
    icon: IconId,
    title: SharedString,
    title_key: Option<SharedString>,
    order: i32,
    on_visible: Option<VisibleCallback>,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("id", &self.id)
            .field("side", &self.side)
            .field("icon", &self.icon)
            .field("title", &self.title)
            .field("title_key", &self.title_key)
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}

impl View {
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            title: id.clone().into(),
            title_key: None,
            id,
            side: SideBar::Left,
            icon: IconName::Check.into(),
            order: 0,
            on_visible: None,
        }
    }

    pub fn at(mut self, side: SideBar) -> Self {
        self.side = side;
        self
    }

    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = icon;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self.title_key = None;
        self
    }

    /// Resolves the view title in the current language on each draw.
    pub fn title_key(mut self, key: impl Into<SharedString>) -> Self {
        self.title_key = Some(key.into());
        self
    }

    fn label(&self, cx: &App) -> SharedString {
        self.title_key
            .as_ref()
            .map_or_else(|| self.title.clone(), |key| yard_i18n::t(cx, key))
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    /// Calls `callback` after this view becomes visible or hidden in a window.
    pub fn on_visible(mut self, callback: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_visible = Some(Rc::new(callback));
        self
    }
}

const DEFAULT_WIDTH: f32 = 16.;
const MIN_WIDTH: f32 = 10.;
const MAX_WIDTH: f32 = 100.;
pub(super) const SASH_WIDTH: Pixels = px(6.);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
/// A window's open flag, selected view ID, and preferred width in rems.
pub struct SideBarState {
    pub open: bool,
    pub view: Option<String>,
    pub width_rems: f32,
}

type ViewFactory = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;
type ViewKey = (String, String);

#[derive(Clone)]
struct RegisteredView {
    view: View,
    factory: ViewFactory,
    badge: Option<u32>,
}

#[derive(Default)]
pub(super) struct WindowBars {
    state: [Option<SideBarState>; 2],
    entities: BTreeMap<ViewKey, AnyView>,
    shown: [Option<ViewKey>; 2],
    drag: Option<SashDrag>,
    focus: Option<[FocusHandle; 6]>,
    controls: BTreeMap<String, Rc<BarControlFocus>>,
    visible_pending: bool,
    focus_pending: Option<(SideBar, String)>,
}

pub(super) struct BarControlFocus {
    pub(super) handle: FocusHandle,
    pub(super) clipped: Cell<bool>,
}

#[derive(Clone)]
struct SashDrag {
    side: SideBar,
    start: Pixels,
    drawn_rems: f32,
    preferred_rems: f32,
    view: Option<String>,
}

#[derive(Default)]
struct BarRegistry {
    config: Bars,
    views: BTreeMap<ViewKey, RegisteredView>,
    initial_views: BTreeMap<SideBar, String>,
}

impl gpui::Global for BarRegistry {}

gpui::actions!(
    yard,
    [
        ToggleLeftSideBar,
        ToggleRightSideBar,
        FocusNextRegion,
        FocusPreviousRegion
    ]
);

/// Installs the application's window bar layout and binds its region shortcuts.
pub fn configure_bars(cx: &mut App, mut bars: Bars) {
    for region in [Region::TitleBar, Region::Body] {
        if !bars.includes(region) {
            tracing::warn!(?region, "required window region cannot be left out");
            bars.excluded &= !(1 << region as u8);
        }
    }
    cx.default_global::<BarRegistry>().config = bars;
    item_menu::register(cx);
    let [left, right] = if cfg!(target_os = "macos") {
        ["cmd-b", "cmd-alt-b"]
    } else {
        ["ctrl-b", "ctrl-alt-b"]
    };
    yard_ui::register_window_bar_colors(cx);
    let _group = tracing::info_span!("keys-bind", count = 5).entered();
    super::register_shell_keys(
        cx,
        vec![
            ("f6", Box::new(FocusNextRegion), None),
            ("shift-f6", Box::new(FocusPreviousRegion), None),
            (left, Box::new(ToggleLeftSideBar), None),
            (right, Box::new(ToggleRightSideBar), None),
            ("escape", Box::new(items::CloseItemPopup), Some("ItemPopup")),
        ],
    );
}

impl Extension {
    /// Registers a view and its per-window body factory.
    pub fn register_view(
        &self,
        cx: &mut App,
        view: View,
        factory: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) {
        let _group = tracing::info_span!(
            "view-register",
            extension = self.name,
            id = view.id,
            side_bar = view.side.name()
        )
        .entered();
        let registry = cx.default_global::<BarRegistry>();
        if let Some(((owner, _), _)) = registry
            .views
            .iter()
            .find(|((owner, id), _)| owner != &self.name && id == &view.id)
        {
            tracing::error!(owner, "duplicate view id");
            log::error!("view {:?} is already registered by {owner}", view.id);
            return;
        }
        if !registry.config.includes(view.side.region()) {
            tracing::info!(region = ?view.side.region(), reason = "region left out", "view refused");
        }
        registry.views.insert(
            (self.name.clone(), view.id.clone()),
            RegisteredView {
                view,
                factory: Rc::new(factory),
                badge: None,
            },
        );
        let windows: Vec<WindowId> = cx
            .try_global::<Registry>()
            .map(|registry| registry.windows.keys().copied().collect())
            .unwrap_or_default();
        if !windows.is_empty() {
            schedule_visible_for(cx, windows);
        }
        cx.refresh_windows();
    }

    /// Checks that `self` registered `id` and that its side bar is included.
    /// Logs an `INFO` refusal inside the caller's `view-show` group otherwise.
    fn own_view_side(&self, cx: &App, id: &str) -> Option<SideBar> {
        let Some(registry) = cx.try_global::<BarRegistry>() else {
            tracing::info!(reason = "unknown view", "refused");
            return None;
        };
        let Some(entry) = registry.views.get(&(self.name.clone(), id.into())) else {
            if let Some(((owner, _), _)) = registry
                .views
                .iter()
                .find(|((owner, view_id), _)| owner != &self.name && view_id == id)
            {
                tracing::info!(owner, reason = "another extension's view", "refused");
            } else {
                tracing::info!(reason = "unknown view", "refused");
            }
            return None;
        };
        let side = entry.view.side;
        if !registry.config.includes(side.region()) {
            tracing::info!(region = ?side.region(), reason = "region left out", "refused");
            return None;
        }
        if !cx.global::<Registry>().extensions.contains_key(&self.name) {
            tracing::info!(reason = "extension is turned off", "refused");
            return None;
        }
        Some(side)
    }

    /// Opens the view's side bar on `id`. Does nothing if `id` is already shown.
    pub fn show_view(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _window = window_span(window, cx);
        let _group =
            tracing::info_span!("view-show", extension = self.name, id, by = "show").entered();
        let Some(side) = self.own_view_side(cx, id) else {
            return;
        };
        change(cx, window, side, |state| {
            state.open = true;
            state.view = Some(id.into());
        });
    }

    /// Closes the side bar when `id` is shown in it; otherwise shows `id`.
    pub fn toggle_view(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _window = window_span(window, cx);
        let _group =
            tracing::info_span!("view-show", extension = self.name, id, by = "toggle").entered();
        let Some(side) = self.own_view_side(cx, id) else {
            return;
        };
        change(cx, window, side, |state| {
            if state.open && state.view.as_deref() == Some(id) {
                state.open = false;
            } else {
                state.open = true;
                state.view = Some(id.into());
            }
        });
    }

    /// Shows `id`, then moves focus to the first control in its side bar once drawn.
    pub fn focus_view(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _window = window_span(window, cx);
        let _group =
            tracing::info_span!("view-show", extension = self.name, id, by = "focus").entered();
        let Some(side) = self.own_view_side(cx, id) else {
            return;
        };
        let window_id = window.window_handle().window_id();
        let already_shown = side_bar_state_in(cx, window_id, side)
            .is_some_and(|state| state.open && state.view.as_deref() == Some(id));
        change(cx, window, side, |state| {
            state.open = true;
            state.view = Some(id.into());
        });
        if has_modal(window, cx) || (already_shown && side.contains_focus(window, cx)) {
            return;
        }
        if let Some(bars) = window_bars(cx, window_id) {
            bars.update(cx, |bars, _| {
                bars.focus_pending = Some((side, id.into()));
            });
            wake_entity(window, bars.downgrade());
        }
    }

    /// Shows an owned view by default in fresh windows. Restored windows keep
    /// their saved side bar state. Call after registering the view.
    pub fn show_view_at_first(&self, cx: &mut App, id: &str) {
        let _group =
            tracing::info_span!("view-show-at-first", extension = self.name, view = id).entered();
        let existing: Vec<_> = cx
            .global::<Registry>()
            .windows
            .values()
            .filter_map(|record| record.bars.upgrade())
            .collect();
        let registry = cx.default_global::<BarRegistry>();
        let Some(view) = registry.views.get(&(self.name.clone(), id.into())) else {
            tracing::info!(
                view = id,
                reason = "view is not owned or registered",
                "refused"
            );
            return;
        };
        let side = view.view.side;
        // Freeze defaults even for windows that have never had a view on this
        // side. Their absent state must not inherit the new startup default.
        let prior = SideBarState {
            open: registry.config.initially_open[side as usize],
            view: registry.initial_views.get(&side).cloned(),
            width_rems: DEFAULT_WIDTH,
        };
        registry.config.initially_open[side as usize] = true;
        registry.initial_views.insert(side, id.into());
        for bars in existing {
            let shown = bars.read(cx).shown[side as usize]
                .as_ref()
                .map(|(_, id)| id.clone());
            bars.update(cx, |bars, _| {
                let entry = bars.state[side as usize].get_or_insert_with(|| prior.clone());
                if entry.view.is_none() {
                    entry.view = shown;
                }
            });
        }
        tracing::debug!("fresh window view set");
        cx.refresh_windows();
    }

    /// Updates the number displayed on a view icon in every window.
    pub fn set_view_badge(&self, cx: &mut App, id: &str, badge: Option<u32>) {
        if let Some(view) = cx
            .default_global::<BarRegistry>()
            .views
            .get_mut(&(self.name.clone(), id.into()))
        {
            view.badge = badge;
            cx.refresh_windows();
        }
    }
}

fn views(cx: &App, side: SideBar) -> Vec<(ViewKey, RegisteredView)> {
    let Some(registry) = cx.try_global::<BarRegistry>() else {
        return Vec::new();
    };
    if !registry.config.includes(side.region()) {
        return Vec::new();
    }
    let mut views: Vec<_> = registry
        .views
        .iter()
        .filter(|((extension, _), entry)| {
            entry.view.side == side && cx.global::<Registry>().extensions.contains_key(extension)
        })
        .map(|(key, view)| (key.clone(), view.clone()))
        .collect();
    views.sort_by(|(ka, a), (kb, b)| {
        (a.view.order, &a.view.id, ka).cmp(&(b.view.order, &b.view.id, kb))
    });
    views
}

pub(super) fn config(cx: &App) -> Bars {
    cx.try_global::<BarRegistry>()
        .map_or_else(Bars::default, |registry| registry.config)
}

pub(crate) fn stored(cx: &App, id: WindowId) -> [Option<SideBarState>; 2] {
    let remembered = remembered(cx, id);
    SideBar::ALL.map(|side| {
        remembered[side as usize]
            .clone()
            .or_else(|| effective_state(cx, side, None))
    })
}

pub(super) fn window_bars(cx: &App, id: WindowId) -> Option<Entity<WindowBars>> {
    cx.try_global::<Registry>()?
        .windows
        .get(&id)?
        .bars
        .upgrade()
}

fn remembered(cx: &App, id: WindowId) -> [Option<SideBarState>; 2] {
    window_bars(cx, id).map_or_else(Default::default, |bars| bars.read(cx).state.clone())
}

pub(super) fn restore_state(cx: &mut App, id: WindowId, state: [Option<SideBarState>; 2]) {
    let Some(bars) = window_bars(cx, id) else {
        return;
    };
    bars.update(cx, |bars, _| {
        bars.state = state.map(|entry| {
            entry.map(|mut state| {
                state.width_rems = if state.width_rems.is_finite() {
                    state.width_rems.clamp(MIN_WIDTH, MAX_WIDTH)
                } else {
                    DEFAULT_WIDTH
                };
                state
            })
        });
    });
}

/// Reads a side bar in `window`, if it has any views.
pub fn side_bar_state(window: &Window, cx: &App, side: SideBar) -> Option<SideBarState> {
    query_state(window, cx)?;
    side_bar_state_in(cx, window.window_handle().window_id(), side)
}

/// The same in `window`; `None` also when that window is gone.
pub(super) fn side_bar_state_in(cx: &App, window: WindowId, side: SideBar) -> Option<SideBarState> {
    let remembered = window_bars(cx, window)?.read(cx).state[side as usize].clone();
    effective_state(cx, side, remembered)
}

fn effective_state(
    cx: &App,
    side: SideBar,
    remembered: Option<SideBarState>,
) -> Option<SideBarState> {
    let views = views(cx, side);
    let first = &views.first()?.1.view.id;
    let mut state = remembered.unwrap_or(SideBarState {
        open: config(cx).initially_open[side as usize],
        view: cx
            .try_global::<BarRegistry>()
            .and_then(|registry| registry.initial_views.get(&side).cloned()),
        width_rems: DEFAULT_WIDTH,
    });
    if !views
        .iter()
        .any(|(_, entry)| Some(&entry.view.id) == state.view.as_ref())
    {
        state.view = Some(first.clone());
    }
    Some(state)
}

pub(super) fn excluded_slot(bars: Bars, parent: &str) -> Option<Region> {
    let region = match parent {
        "title_bar" => Region::TitleBar,
        "status_bar" => Region::StatusBar,
        "body" => Region::Body,
        _ => return None,
    };
    (!bars.includes(region)).then_some(region)
}

fn change(
    cx: &mut App,
    window: &mut Window,
    side: SideBar,
    update: impl FnOnce(&mut SideBarState),
) {
    let _window = window_span(window, cx);
    let window_id = window.window_handle().window_id();
    let Some(mut state) = side_bar_state_in(cx, window_id, side) else {
        return;
    };
    let previous = state.clone();
    update(&mut state);
    if state != previous {
        let show = (state.open, &state.view) != (previous.open, &previous.view);
        let _group = show.then(|| {
            tracing::info_span!(
                "side-bar-show",
                side_bar = side.name(),
                view = state.view.as_deref().unwrap_or(""),
                open = state.open
            )
            .entered()
        });
        if previous.open && !state.open && side.contains_focus(window, cx) {
            if let Some(handle) = pages::remembered_body_focus(window, cx) {
                tracing::debug!(target = "body", "focus moved");
                handle.focus(window, cx);
            } else if let Some(handle) =
                state_of(window_id, cx).and_then(|state| state.borrow().root_focus_handle.clone())
            {
                tracing::debug!(target = "window", "focus moved");
                handle.focus(window, cx);
            }
        }
        let Some(bars) = window_bars(cx, window_id) else {
            return;
        };
        bars.update(cx, |bars, _| {
            if show && bars.drag.as_ref().is_some_and(|drag| drag.side == side) {
                bars.drag = None;
            }
            if show
                && let Some((pending_side, pending_view)) = &bars.focus_pending
                && *pending_side == side
                && (!state.open || state.view.as_deref() != Some(pending_view.as_str()))
            {
                bars.focus_pending = None;
            }
            // A temporary fallback stays on screen until the remembered view returns.
            // Opening, closing or resizing the fallback does not replace that preference.
            if state.view == previous.view
                && let Some(remembered) = &bars.state[side as usize]
            {
                state.view.clone_from(&remembered.view);
            }
            bars.state[side as usize] = Some(state);
        });
        crate::session::layout_changed(cx);
        if show {
            schedule_visible(window, cx);
        }
        wake_entity(window, bars.downgrade());
    }
}

/// Creates the window's view for `key` if missing. Returns `false` if the
/// window has been closed.
fn ensure_view(window: &mut Window, cx: &mut App, key: &ViewKey) -> bool {
    let id = window.window_handle().window_id();
    let factory = {
        let Some(bars) = window_bars(cx, id) else {
            return false;
        };
        if bars.read(cx).entities.contains_key(key) {
            return true;
        }
        cx.try_global::<BarRegistry>()
            .and_then(|registry| registry.views.get(key))
            .map(|entry| entry.factory.clone())
    };
    let Some(factory) = factory else {
        return true;
    };
    let entity = factory(window, cx);
    let Some(bars) = window_bars(cx, id) else {
        return false;
    };
    bars.update(cx, |bars, _| {
        bars.entities.insert(key.clone(), entity);
    });
    true
}

fn notify_visible(window: &mut Window, cx: &mut App, key: &ViewKey, visible: bool) {
    let callback = cx
        .try_global::<BarRegistry>()
        .and_then(|registry| registry.views.get(key))
        .and_then(|entry| entry.view.on_visible.clone());
    if let Some(callback) = callback {
        tracing::debug!(id = %key.1, visible, "view visible");
        callback(visible, window, cx);
    }
}

/// Builds the views shown in a new or restored window before its first frame,
/// and schedules the deferred `on_visible` notifications.
pub(super) fn open_window(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    for side in SideBar::ALL {
        if let Some(key) = open_view_key(cx, id, side) {
            ensure_view(window, cx, &key);
        }
    }
    schedule_visible(window, cx);
}

fn open_view_key(cx: &App, id: WindowId, side: SideBar) -> Option<ViewKey> {
    let remembered = remembered(cx, id)[side as usize].clone();
    let selected = effective_state(cx, side, remembered)
        .filter(|state| state.open)?
        .view?;
    views(cx, side)
        .into_iter()
        .find(|(_, entry)| entry.view.id == selected)
        .map(|(key, _)| key)
}

/// Schedules a single deferred visibility reconciliation for `window`.
fn schedule_visible(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(bars) = window_bars(cx, id) else {
        return;
    };
    if bars.update(cx, |bars, _| {
        std::mem::replace(&mut bars.visible_pending, true)
    }) {
        return;
    }
    window.defer(cx, sync_visible);
}

fn schedule_visible_for(cx: &mut App, ids: Vec<WindowId>) {
    let mut pending = Vec::new();
    for id in ids {
        let Some(bars) = window_bars(cx, id) else {
            continue;
        };
        if !bars.update(cx, |bars, _| {
            std::mem::replace(&mut bars.visible_pending, true)
        }) {
            pending.push(id);
        }
    }
    if pending.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        for handle in cx.windows() {
            if pending.contains(&handle.window_id()) {
                handle
                    .update(cx, |_, window, cx| sync_visible(window, cx))
                    .ok(); // The window may have closed before the deferred sync ran.
            }
        }
    });
}

fn sync_visible(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(bars) = window_bars(cx, id) else {
        return;
    };
    bars.update(cx, |bars, _| {
        bars.visible_pending = false;
    });

    // Pin each empty side once the window is built or a view registers, so the
    // first choice is never overwritten by a later lower-ordered view.
    for side in SideBar::ALL {
        if bars.read(cx).state[side as usize].is_none()
            && let Some(state) = stored(cx, id)[side as usize].clone()
        {
            bars.update(cx, |bars, _| {
                bars.state[side as usize] = Some(state);
            });
        }
    }

    // Update `shown` before releasing the entity lease so callbacks see the
    // new state and can call any public API without re-entering a lease.
    let mut transitions = Vec::new();
    for side in SideBar::ALL {
        let desired = open_view_key(cx, id, side);
        let current = bars.read(cx).shown[side as usize].clone();
        if desired != current {
            bars.update(cx, |bars, _| {
                bars.shown[side as usize] = desired.clone();
            });
            transitions.push((current, desired));
        }
    }

    if transitions.is_empty() {
        return;
    }

    for (outgoing, incoming) in transitions {
        if let Some(key) = outgoing {
            notify_visible(window, cx, &key, false);
        }
        if let Some(key) = incoming {
            if !ensure_view(window, cx, &key) {
                return;
            }
            notify_visible(window, cx, &key, true);
        }
    }

    notify_bars(window, cx);
}

/// Notifies `entity` on the next frame because an inactive window is drawn
/// only when its platform frame source is woken.
pub(super) fn wake_entity<T: 'static>(window: &Window, entity: WeakEntity<T>) {
    window.on_next_frame(move |_, cx| {
        if let Some(entity) = entity.upgrade() {
            entity.update(cx, |_, cx| cx.notify());
        }
    });
}

pub(super) fn notify_bars(window: &Window, cx: &App) {
    if let Some(bars) = window_bars(cx, window.window_handle().window_id()) {
        wake_entity(window, bars.downgrade());
    }
}

pub(super) fn toggle(cx: &mut App, window: &mut Window, side: SideBar) {
    change(cx, window, side, |state| state.open = !state.open);
}

pub(super) fn toggle_control(
    window: &Window,
    cx: &mut App,
    side: SideBar,
) -> Option<gpui::Stateful<Div>> {
    let window_id = window.window_handle().window_id();
    let open = side_bar_state_in(cx, window_id, side)?.open;
    let id = match side {
        SideBar::Left => "yard-toggle-left",
        SideBar::Right => "yard-toggle-right",
    };
    let label = match side {
        SideBar::Left => "yard_shell.action.toggle_left_side_bar",
        SideBar::Right => "yard_shell.action.toggle_right_side_bar",
    };
    let icon = match (side, open) {
        (SideBar::Left, true) => IconName::ThreadsSidebarLeftOpen,
        (SideBar::Left, false) => IconName::ThreadsSidebarLeftClosed,
        (SideBar::Right, true) => IconName::ThreadsSidebarRightOpen,
        (SideBar::Right, false) => IconName::ThreadsSidebarRightClosed,
    };
    Some(
        control(
            id.into(),
            yard_i18n::t(cx, label),
            icon.into(),
            open,
            open.then_some(side),
            None,
            window_id,
            cx,
        )
        .aria_expanded(open)
        .on_click(move |_, window, cx| {
            if !clipped_in(window, cx, id) {
                toggle(cx, window, side)
            }
        }),
    )
}

/// The focus handle of a bar control in the window, kept across frames.
pub(super) fn control_focus(cx: &mut App, window: WindowId, id: &str) -> Rc<BarControlFocus> {
    let bars = window_bars(cx, window).expect("shell window owns its bar state");
    let existing = bars.read(cx).controls.get(id).cloned();
    existing.unwrap_or_else(|| {
        let focus = Rc::new(BarControlFocus {
            handle: cx.focus_handle().tab_stop(true),
            clipped: Cell::new(false),
        });
        bars.update(cx, |bars, _| {
            bars.controls.insert(id.into(), focus.clone());
        });
        focus
    })
}

/// Drops the window's bar controls whose id starts with `prefix`.
pub(super) fn forget_controls(cx: &mut App, window: WindowId, prefix: &str) {
    if let Some(bars) = window_bars(cx, window) {
        bars.update(cx, |bars, _| {
            bars.controls.retain(|id, _| !id.starts_with(prefix));
        });
    }
}

/// Whether `handle` is a bar control that was fully clipped when last drawn.
pub(super) fn handle_clipped(cx: &App, window: WindowId, handle: &FocusHandle) -> bool {
    window_bars(cx, window).is_some_and(|bars| {
        bars.read(cx)
            .controls
            .values()
            .any(|control| &control.handle == handle && control.clipped.get())
    })
}

/// Whether the window's bar control `id` was fully clipped when last drawn: a
/// fully clipped control ignores clicks, `enter`, and `space`.
fn clipped_in(window: &Window, cx: &App, id: &str) -> bool {
    control_clipped(cx, window.window_handle().window_id(), id) == Some(true)
}

/// Whether a bar control was fully clipped when last drawn.
pub(super) fn control_clipped(cx: &App, window: WindowId, id: &str) -> Option<bool> {
    let bars = window_bars(cx, window)?;
    let control = bars.read(cx).controls.get(id)?;
    Some(control.clipped.get())
}

pub(super) fn control_handle(cx: &App, window: WindowId, id: &str) -> Option<FocusHandle> {
    let bars = window_bars(cx, window)?;
    let control = bars.read(cx).controls.get(id)?;
    Some(control.handle.clone())
}

#[allow(clippy::too_many_arguments)]
fn control(
    id: String,
    title: SharedString,
    icon: IconId,
    selected: bool,
    closes: Option<SideBar>,
    badge: Option<(&str, u32)>,
    window: WindowId,
    cx: &mut App,
) -> gpui::Stateful<Div> {
    let focus = control_focus(cx, window, &id);
    let handle = focus.handle.clone();
    let paint_focus = handle.clone();
    let control = yard_ui::h_flex()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .size(gpui::rems(1.5))
        .flex_none()
        .justify_center()
        .role(Role::Button)
        .aria_label(title.clone())
        .aria_toggled(if selected {
            gpui::accesskit::Toggled::True
        } else {
            gpui::accesskit::Toggled::False
        })
        .tooltip(yard_ui::Tooltip::text(title))
        .rounded_sm()
        .when(selected, |control| {
            control.when_some(
                yard_ui::color("ghost_element_selected", cx),
                |control, color| control.bg(color),
            )
        })
        .when_some(
            yard_ui::color("ghost_element_hover", cx),
            |control, color| {
                control.hover(|style| {
                    let style = style.bg(color);
                    if yard_ui::forced_colors_active(cx) {
                        let style = style
                            .text_color(yard_ui::color("border_selected", cx).unwrap())
                            .border_1()
                            .border_color(yard_ui::color("border_selected", cx).unwrap());
                        if selected { style.border_l_2() } else { style }
                    } else {
                        style
                    }
                })
            },
        )
        .when(yard_ui::forced_colors_active(cx), |control| {
            control
                .text_color(
                    yard_ui::color(if selected { "border_selected" } else { "text" }, cx).unwrap(),
                )
                .when(selected, |c| {
                    c.border_l_2()
                        .border_color(yard_ui::color("border_selected", cx).unwrap())
                })
        })
        .relative()
        // A fully clipped control leaves the tab order until it shows again.
        .track_focus(&focus.handle.clone().tab_stop(!focus.clipped.get()))
        .child(
            canvas(
                move |bounds, window, cx| {
                    let clipped = fully_clipped(bounds, window);
                    if focus.clipped.replace(clipped) != clipped {
                        notify_bars(window, cx);
                    }
                },
                move |bounds, (), window, cx| {
                    if yard_ui::forced_colors_active(cx)
                        && paint_focus.is_focused(window)
                        && window.last_input_was_keyboard()
                    {
                        let palette = yard_ui::palette(cx);
                        let radius = yard_ui::Space::S2.rems(cx).to_pixels(window.rem_size());
                        let line = gpui::px(1.); // ui-rules: 1 px focus strokes
                        for (bounds, edge) in [
                            (bounds, palette.text),
                            (bounds.dilate(-line), palette.background),
                        ] {
                            window.paint_quad(gpui::quad(
                                bounds,
                                gpui::Corners::all(radius),
                                palette.background.opacity(0.),
                                line,
                                edge,
                                gpui::BorderStyle::Solid,
                            ));
                        }
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .cursor_pointer()
        .when(cfg!(target_os = "windows"), |control| control.occlude())
        .on_mouse_down(gpui::MouseButton::Left, {
            // A press focuses the control, as GPUI's focus transfer would, and
            // stops before the bar starts a window drag.
            move |_, window, cx| {
                if !window.default_prevented() {
                    // Leave focus in a closing panel until the click restores
                    // the body's control. A cancelled press keeps the panel.
                    if !closes.is_some_and(|side| side.contains_focus(window, cx)) {
                        handle.focus(window, cx);
                    }
                    window.prevent_default();
                }
                cx.stop_propagation();
            }
        });
    if let Some((view, count)) = badge {
        let pill = format!("yard-view-badge-{view}");
        let glyph = format!("yard-view-glyph-{view}");
        let (label, width) = match count {
            0..=9 => (count.to_string(), 0.75),
            10..=99 => (count.to_string(), 0.875),
            _ => ("99+".into(), 1.125),
        };
        let pill_height = gpui::rems(0.5625);
        let palette = yard_ui::palette(cx);
        control
            .aria_description(count.to_string())
            .child(
                div()
                    .absolute()
                    .left(gpui::rems(0.125))
                    .bottom_0()
                    .debug_selector(move || glyph.clone())
                    .child(Icon::new(icon).size(IconSize::Small)),
            )
            .child(
                yard_ui::h_flex()
                    .absolute()
                    .top_0()
                    .right_0()
                    .debug_selector(move || pill.clone())
                    .w(gpui::rems(width))
                    .h(pill_height)
                    .justify_center()
                    .rounded_full()
                    .bg(palette.text)
                    .text_color(palette.background)
                    .text_size(gpui::rems(0.4375))
                    .line_height(pill_height)
                    .child(label),
            )
    } else {
        control.child(Icon::new(icon))
    }
}

pub(super) fn icons(
    window: &Window,
    cx: &mut App,
    side: SideBar,
    place: ViewIcons,
) -> Vec<gpui::Stateful<Div>> {
    if config(cx).icons[side as usize] != place {
        return Vec::new();
    }
    let window_id = window.window_handle().window_id();
    let Some(state) = side_bar_state_in(cx, window_id, side) else {
        return Vec::new();
    };
    if place == ViewIcons::TitleBar && !state.open {
        return Vec::new();
    }
    views(cx, side)
        .into_iter()
        .map(|(_, entry)| {
            let title = entry.view.label(cx);
            let View { id, icon, .. } = entry.view;
            let selector = format!("yard-view-icon-{id}");
            let selected = state.open && state.view.as_ref() == Some(&id);
            let selector_id = selector.clone();
            control(
                selector,
                title,
                icon,
                selected,
                (selected && place == ViewIcons::ActivityBar).then_some(side),
                entry.badge.map(|badge| (id.as_str(), badge)),
                window_id,
                cx,
            )
            .on_click(move |_, window, cx| {
                if clipped_in(window, cx, &selector_id) {
                    return;
                }
                change(cx, window, side, |state| {
                    let same = state.view.as_ref() == Some(&id);
                    state.open = place == ViewIcons::TitleBar || !state.open || !same;
                    state.view = Some(id.clone());
                });
            })
        })
        .collect()
}

pub(super) fn activity_width(cx: &App, window: &Window) -> Pixels {
    if config(cx).includes(Region::ActivityBar)
        && (SideBar::ALL.into_iter().any(|side| {
            config(cx).icons[side as usize] == ViewIcons::ActivityBar && !views(cx, side).is_empty()
        }) || items::in_activity_bar(cx))
    {
        window.rem_size() * 3.
    } else {
        Pixels::ZERO
    }
}

pub(super) fn widths(cx: &App, window: &Window) -> [Pixels; 2] {
    let rem = window.rem_size();
    let preferred = SideBar::ALL.map(|side| {
        side_bar_state_in(cx, window.window_handle().window_id(), side)
            .filter(|state| state.open)
            .map_or(0., |state| state.width_rems)
    });
    let minimum = preferred.map(|width| if width > 0. { MIN_WIDTH } else { 0. });
    let extra = preferred.iter().sum::<f32>() - minimum.iter().sum::<f32>();
    let room = (yard_ui::client_content_width(window) - activity_width(cx, window)) / rem - 5.;
    let fraction = if extra > 0. {
        ((room - minimum.iter().sum::<f32>()) / extra).clamp(0., 1.)
    } else {
        0.
    };
    std::array::from_fn(|i| rem * (minimum[i] + (preferred[i] - minimum[i]) * fraction))
}

pub(super) fn segments(meet: Meet, cx: &App, window: &Window) -> [Pixels; 2] {
    if meet == Meet::Plain {
        return [Pixels::ZERO; 2];
    }
    let [left, right] = widths(cx, window);
    [
        if left > Pixels::ZERO {
            left + activity_width(cx, window)
        } else {
            left
        },
        right,
    ]
}

pub(super) fn activity(window: &mut Window, cx: &mut App) -> Option<gpui::Stateful<Div>> {
    if !config(cx).includes(Region::ActivityBar) {
        return None;
    }
    let icons: Vec<_> = SideBar::ALL
        .into_iter()
        .flat_map(|side| icons(window, cx, side, ViewIcons::ActivityBar))
        .collect();
    let top = items::elements(window, cx, items::Bar::Activity(items::End::Top));
    let bottom = items::elements(window, cx, items::Bar::Activity(items::End::Bottom));
    (!icons.is_empty() || !top.is_empty() || !bottom.is_empty()).then(|| {
        yard_ui::v_flex()
            .id("yard-activity-bar")
            .debug_selector(|| "yard-activity-bar".into())
            .w(gpui::rems(3.))
            .h_full()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .role(Role::Toolbar)
            .aria_label(yard_i18n::t(cx, "yard_shell.window_bars.activity_bar"))
            .when_some(
                yard_ui::color("yard.activity-bar-background", cx),
                |bar, color| bar.bg(color),
            )
            .when_some(
                yard_ui::color("yard.activity-bar-border", cx),
                |bar, color| bar.border_r_1().border_color(color),
            )
            // The top group clips when the bar is short; the bottom group stays.
            .child(
                yard_ui::v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .overflow_hidden()
                    .children(icons.into_iter().map(|icon| {
                        yard_ui::production_a11y_element(icon, |_, _, _, _| Vec::new())
                    }))
                    .children(top),
            )
            // The bottom group clips too when it alone does not fit.
            .child(
                yard_ui::v_flex()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .overflow_hidden()
                    .children(bottom),
            )
    })
}

pub(super) fn panel(
    side: SideBar,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui::Stateful<Div>> {
    let id = window.window_handle().window_id();
    let selected = side_bar_state_in(cx, id, side)
        .filter(|state| state.open)?
        .view?;
    let (key, entry) = views(cx, side)
        .into_iter()
        .find(|(_, entry)| entry.view.id == selected)?;
    let (view, focus_due) = {
        let bars = window_bars(cx, id)?;
        let bars = bars.read(cx);
        (
            bars.entities.get(&key)?.clone(),
            bars.focus_pending
                .as_ref()
                .is_some_and(|(pending_side, pending_view)| {
                    *pending_side == side && pending_view == &selected
                }),
        )
    };
    let selector = match side {
        SideBar::Left => "yard-left-side-bar",
        SideBar::Right => "yard-right-side-bar",
    };
    Some(
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .role(Role::Group)
            .aria_label(entry.view.label(cx))
            .w(width)
            .h_full()
            .flex_none()
            .relative()
            .when_some(
                yard_ui::color("yard.side-bar-background", cx),
                |bar, color| bar.bg(color),
            )
            .when(focus_due, |bar| {
                bar.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, cx| {
                            window.defer(cx, move |window, cx| {
                                run_pending_focus(window, cx, side);
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .when_some(yard_ui::color("yard.side-bar-border", cx), |bar, color| {
                        match side {
                            SideBar::Left => bar.border_r_1(),
                            SideBar::Right => bar.border_l_1(),
                        }
                        .border_color(color)
                    })
                    .child(view),
            ),
    )
}

pub(super) fn sash(side: SideBar, width: Pixels, inset: Pixels) -> gpui::Stateful<Div> {
    let selector = match side {
        SideBar::Left => "yard-sash-left",
        SideBar::Right => "yard-sash-right",
    };
    div()
        .id(selector)
        .debug_selector(move || selector.into())
        .absolute()
        .top_0()
        .map(|sash| match side {
            SideBar::Left => sash.left(inset - SASH_WIDTH / 2.),
            SideBar::Right => sash.right(inset - SASH_WIDTH / 2.),
        })
        .w(SASH_WIDTH)
        .h_full()
        .cursor_col_resize()
        .capture_any_mouse_down(move |event, window, cx| {
            if event.button != gpui::MouseButton::Left {
                return;
            }
            window.prevent_default();
            let id = window.window_handle().window_id();
            let Some(state) = side_bar_state_in(cx, id, side).filter(|state| state.open) else {
                return;
            };
            if event.click_count == 2 {
                end_drag(window, cx);
                change(cx, window, side, |state| state.width_rems = DEFAULT_WIDTH);
            } else {
                let rem = window.rem_size();
                if let Some(bars) = window_bars(cx, id) {
                    bars.update(cx, |bars, _| {
                        bars.drag = Some(SashDrag {
                            side,
                            start: event.position.x,
                            drawn_rems: width / rem,
                            preferred_rems: state.width_rems,
                            view: state.view,
                        });
                    });
                }
            }
            cx.stop_propagation();
        })
}

fn resize_drag(event: &gpui::MouseMoveEvent, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(drag) = window_bars(cx, id).and_then(|bars| bars.read(cx).drag.clone()) else {
        return;
    };
    let side = drag.side;
    if !side_bar_state_in(cx, id, side).is_some_and(|state| state.open && state.view == drag.view) {
        end_drag(window, cx);
        return;
    }
    let direction = if side == SideBar::Left { 1. } else { -1. };
    let width = drag.drawn_rems + direction * (event.position.x - drag.start) / window.rem_size();
    if width < MIN_WIDTH - 0.01 {
        change(cx, window, side, |state| {
            state.open = false;
            state.width_rems = drag.preferred_rems;
        });
    } else {
        change(cx, window, side, |state| {
            state.width_rems = width.clamp(MIN_WIDTH, MAX_WIDTH)
        });
    }
    cx.stop_propagation();
}

pub(super) fn end_drag(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if let Some(bars) = window_bars(cx, id) {
        bars.update(cx, |bars, _| {
            bars.drag = None;
        });
    }
}

pub(super) fn drag_events() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, (), window, _| {
            // This capture listener runs before the sash handles a new press.
            window.on_mouse_event(|event: &gpui::MouseDownEvent, phase, window, cx| {
                if phase.capture() && event.button == gpui::MouseButton::Left {
                    end_drag(window, cx);
                }
            });
            window.on_mouse_event(|event: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase.capture() {
                    if event.pressed_button == Some(gpui::MouseButton::Left) {
                        resize_drag(event, window, cx);
                    } else {
                        end_drag(window, cx);
                    }
                }
            });
            window.on_mouse_event(|event: &gpui::MouseUpEvent, phase, window, cx| {
                if phase.capture() && event.button == gpui::MouseButton::Left {
                    end_drag(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

pub(super) fn fully_clipped(bounds: Bounds<Pixels>, window: &Window) -> bool {
    let visible = bounds.intersect(&window.content_mask().bounds).size;
    visible.width <= Pixels::ZERO || visible.height <= Pixels::ZERO
}

fn first_control_in_region(
    region: &FocusHandle,
    id: WindowId,
    window: &mut Window,
    cx: &mut App,
) -> Option<FocusHandle> {
    // GPUI only exposes tab-order traversal as a focus mutation. Probe
    // synchronously; callers restore the previous focus if nothing matches.
    region.focus(window, cx);
    let mut visited = Vec::new();
    loop {
        window.focus_next(cx);
        let target = window.focused(cx).filter(|target| {
            target != region && region.contains(target, window) && !visited.contains(target)
        })?;
        // TODO(window-bars): GPUI does not expose paint bounds for arbitrary
        // focus handles inside contributed views. Check shell-tracked nodes.
        // https://github.com/Riso-platform-factory/YARD/issues/77
        let clipped = state_of(id, cx).is_some_and(|state| {
            state
                .borrow()
                .nodes
                .records
                .borrow()
                .values()
                .filter_map(|node| node.focus.as_ref())
                .any(|node| {
                    node.clipped.get()
                        && (node.handle == target || node.handle.contains(&target, window))
                })
        });
        let clipped_control = window_bars(cx, id).is_some_and(|bars| {
            bars.read(cx)
                .controls
                .values()
                .any(|control| control.clipped.get() && control.handle == target)
        });
        if !clipped && !clipped_control {
            return Some(target);
        }
        visited.push(target);
    }
}

fn restore_focus(previous: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    if let Some(previous) = previous {
        previous.focus(window, cx);
    } else {
        window.blur(cx);
    }
}

fn run_pending_focus(window: &mut Window, cx: &mut App, side: SideBar) {
    let id = window.window_handle().window_id();
    let Some(bars) = window_bars(cx, id) else {
        return;
    };
    let Some((pending_view, region)) = ({
        let bars = bars.read(cx);
        bars.focus_pending
            .as_ref()
            .filter(|(pending_side, _)| *pending_side == side)
            .and_then(|(_, pending_view)| {
                bars.focus
                    .as_ref()
                    .map(|focus| (pending_view.clone(), focus[side.region() as usize].clone()))
            })
    }) else {
        return;
    };
    bars.update(cx, |bars, _| {
        bars.focus_pending = None;
    });
    if has_modal(window, cx)
        || !side_bar_state_in(cx, id, side)
            .is_some_and(|state| state.open && state.view.as_deref() == Some(pending_view.as_str()))
        || side.contains_focus(window, cx)
    {
        return;
    }
    let previous = window.focused(cx);
    if let Some(target) = first_control_in_region(&region, id, window, cx) {
        target.focus(window, cx);
        if let Some(shell) = window.root::<Shell>().flatten() {
            shell.update(cx, |shell, cx| shell.sync_focus(window, cx));
        }
        tracing::debug!(side_bar = side.name(), "focus moved");
    } else {
        restore_focus(previous, window, cx);
    }
}

pub(super) fn cycle(
    forward: bool,
    window: &mut Window,
    cx: &mut App,
    sync_focus: impl FnOnce(&Window, &App),
) {
    let id = window.window_handle().window_id();
    let Some(focus) = window_bars(cx, id).and_then(|bars| bars.read(cx).focus.clone()) else {
        return;
    };
    let previous = window.focused(cx);
    let current = previous.as_ref().and_then(|previous| {
        focus
            .iter()
            .position(|region| region.contains(previous, window))
    });
    let start = current.unwrap_or(if forward { 5 } else { 0 });
    let mut destination = None;
    for step in 1..=if current.is_some() { 5 } else { 6 } {
        let i = (start + if forward { step } else { 6 - step }) % 6;
        if let Some(target) = first_control_in_region(&focus[i], id, window, cx) {
            destination = Some((i, target));
            break;
        }
    }
    restore_focus(previous, window, cx);
    if let Some((i, target)) = destination {
        let name = [
            "title-bar",
            "activity-bar",
            "left-side-bar",
            "body",
            "right-side-bar",
            "status-bar",
        ][i];
        let _group = tracing::info_span!("window-focus-region", region = name).entered();
        target.focus(window, cx);
        sync_focus(window, cx);
        tracing::debug!("region focused");
    }
}

/// The focus handle of the window's region `index` (0 title bar, 1 Activity
/// Bar, 2 left side bar, 3 body, 4 right side bar, 5 status bar).
pub(super) fn region_focus(cx: &App, window: WindowId, index: usize) -> Option<FocusHandle> {
    let bars = window_bars(cx, window)?;
    let focus = bars.read(cx).focus.as_ref()?;
    focus.get(index).cloned()
}

pub(super) fn prepare_window(window: &Window, cx: &mut App, focus: [FocusHandle; 6]) {
    let id = window.window_handle().window_id();
    if let Some(bars) = window_bars(cx, id) {
        bars.update(cx, |bars, _| {
            bars.focus = Some(focus);
        });
    }
}
