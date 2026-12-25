use super::*;
use gpui::{AnyElement, ScrollHandle, WeakFocusHandle, WindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageClose {
    Tab,
    Window,
    Quit,
}

type CloseCallback = Rc<dyn Fn(PageClose, &mut Window, &mut App)>;

/// A page an extension shows in the body, in place of the application's root.
#[derive(Clone)]
pub struct Page {
    id: String,
    title: SharedString,
    title_key: Option<SharedString>,
    on_close: Option<CloseCallback>,
    restore_span: Option<Rc<dyn Fn() -> tracing::Span>>,
}

impl Page {
    /// A page titled with its id until `title` names it.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            title: id.clone().into(),
            title_key: None,
            id,
            on_close: None,
            restore_span: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self.title_key = None;
        self
    }

    /// Runs after this tab is removed, including when its window closes.
    pub fn on_close(
        mut self,
        callback: impl Fn(PageClose, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(callback));
        self
    }

    /// Supplies a lifecycle group surrounding restoration of this tab in each window.
    pub fn restore_span(mut self, span: impl Fn() -> tracing::Span + 'static) -> Self {
        self.restore_span = Some(Rc::new(span));
        self
    }

    /// Resolves the page title in the current language on each draw.
    pub fn title_key(mut self, key: impl Into<SharedString>) -> Self {
        self.title_key = Some(key.into());
        self
    }

    fn label(&self, cx: &App) -> SharedString {
        self.title_key
            .as_ref()
            .map_or_else(|| self.title.clone(), |key| yard_i18n::t(cx, key))
    }
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("id", &self.id)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

/// One tab of a page's `Tabs`.
#[derive(Clone, Debug)]
pub struct Tab {
    id: SharedString,
    label: SharedString,
    closable: bool,
}

impl Tab {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            closable: false,
        }
    }

    /// Gives the tab a close button that calls the `Tabs`' `on_close`.
    pub fn closable(mut self) -> Self {
        self.closable = true;
        self
    }
}

type TabCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// A tab navigation the shell draws in the middle of a bar.
#[derive(Clone)]
pub struct Tabs {
    tabs: Vec<Tab>,
    selected: Option<SharedString>,
    on_select: Option<TabCallback>,
    on_close: Option<TabCallback>,
}

impl Tabs {
    pub fn new(tabs: impl IntoIterator<Item = Tab>) -> Self {
        Self {
            tabs: tabs.into_iter().collect(),
            selected: None,
            on_select: None,
            on_close: None,
        }
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// Called with a tab's id when it is clicked.
    pub fn on_select(mut self, on_select: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// Called with a closable tab's id when its close button is clicked.
    pub fn on_close(mut self, on_close: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }
}

/// What a page puts in the middle of a bar: `Tabs` or a list of `Item`s.
#[derive(Clone)]
pub struct Zone(ZoneKind);

#[derive(Clone)]
enum ZoneKind {
    Tabs(Tabs),
    Items(Vec<Item>),
}

impl From<Tabs> for Zone {
    fn from(tabs: Tabs) -> Self {
        Self(ZoneKind::Tabs(tabs))
    }
}

impl From<Vec<Item>> for Zone {
    fn from(items: Vec<Item>) -> Self {
        Self(ZoneKind::Items(items))
    }
}

impl<const N: usize> From<[Item; N]> for Zone {
    fn from(items: [Item; N]) -> Self {
        Self(ZoneKind::Items(items.into()))
    }
}

/// The middle of the status bar, as a page claims it.
#[derive(Clone, Default)]
pub struct PageBars {
    status: Option<Zone>,
}

impl PageBars {
    /// No status bar claim.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status_bar(mut self, zone: impl Into<Zone>) -> Self {
        self.status = Some(zone.into());
        self
    }
}

fn kind(zone: Option<&Zone>) -> &'static str {
    match zone.map(|zone| &zone.0) {
        Some(ZoneKind::Tabs(_)) => "tabs",
        Some(ZoneKind::Items(_)) => "items",
        None => "none",
    }
}

type PageFactory = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

struct RegisteredPage {
    owner: String,
    page: Page,
    factory: PageFactory,
}

#[derive(Default)]
struct WindowPages {
    /// The open page tabs, in order.
    stack: Vec<String>,
    closing_session: Option<ClosedPages>,
    selected: Option<String>,
    reveal_selection: bool,
    previous: BTreeMap<Option<String>, Option<String>>,
    focus: BTreeMap<String, WeakFocusHandle>,
    views: BTreeMap<String, AnyView>,
    claims: BTreeMap<String, PageBars>,
    /// Each page's claim number: a page's items are keyed by it, so a new
    /// claim never mistakes an old item for its own.
    generations: BTreeMap<String, u64>,
    scroll: BTreeMap<(String, bool), ScrollHandle>,
    /// Tracked around the showing page, to move the focus into it.
    container: Option<FocusHandle>,
    /// The exact handle that had the focus in the root when a page first
    /// showed over it.
    root_focus: Option<WeakFocusHandle>,
    /// The focus move due once the body shows its change, decided by the
    /// first page operation since the last draw and done once.
    transition: Option<Transition>,
    focus_owner: Option<Option<String>>,
    focus_subscriptions: Vec<gpui::Subscription>,
    strip_bounds: Option<Bounds<Pixels>>,
    strip_min_width: Pixels,
}

struct ClosedPages {
    stack: Vec<String>,
    selected: Option<String>,
}

struct Transition {
    /// What had the focus when the first operation ran.
    recorded: Option<FocusHandle>,
    /// The page showing then, or `None` for the root.
    from: Option<String>,
    /// A navigator explicitly asked to focus even an already selected page.
    explicit: bool,
    /// Whether the focus follows the body: it was in the body or nowhere, and
    /// no modal was open.
    follows: bool,
}

#[derive(Default)]
struct PageRegistry {
    pages: BTreeMap<String, RegisteredPage>,
    windows: BTreeMap<WindowId, WindowPages>,
    startup: Option<Vec<String>>,
    suppress_session: bool,
}

impl gpui::Global for PageRegistry {}

/// Suppresses session pages in every window and opens these in the first startup window.
pub fn set_startup_pages(cx: &mut App, pages: Vec<String>) {
    let registry = cx.default_global::<PageRegistry>();
    registry.startup = Some(pages);
    registry.suppress_session = true;
}

pub(super) fn restores_session(cx: &App) -> bool {
    !cx.try_global::<PageRegistry>()
        .is_some_and(|registry| registry.suppress_session)
}

pub(super) fn restore_startup(cx: &mut App, window: WindowId) {
    if let Some(ids) = cx.default_global::<PageRegistry>().startup.take() {
        let selected = ids.last().cloned();
        restore_pages(cx, window, ids, selected, false);
    }
}

/// The page registered under `id`, if its extension is on.
fn registered<'a>(cx: &'a App, id: &str) -> Option<&'a RegisteredPage> {
    let page = cx.try_global::<PageRegistry>()?.pages.get(id)?;
    cx.global::<Registry>()
        .extensions
        .contains_key(&page.owner)
        .then_some(page)
}

fn window_pages(cx: &mut App, window: WindowId) -> &mut WindowPages {
    cx.default_global::<PageRegistry>()
        .windows
        .entry(window)
        .or_default()
}

fn stack(cx: &App, window: WindowId) -> Vec<String> {
    cx.try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window))
        .map(|pages| {
            pages
                .stack
                .iter()
                .filter(|id| registered(cx, id).is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// The pages open above the root in the current shell window, bottom to top.
pub fn open_pages(cx: &App) -> Vec<String> {
    selected_window(cx).map_or_else(Vec::new, |window| stack(cx, window))
}

/// The page showing in the window, if not the root.
pub(super) fn top(cx: &App, window: WindowId) -> Option<String> {
    cx.try_global::<PageRegistry>()?
        .windows
        .get(&window)?
        .selected
        .clone()
        .filter(|id| registered(cx, id).is_some())
}

/// The pages open in the window, for the session.
pub(crate) fn stored(cx: &App, window: WindowId) -> Vec<String> {
    if let Some(closed) = cx
        .try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window))
        .and_then(|pages| pages.closing_session.as_ref())
    {
        return closed.stack.clone();
    }
    stack(cx, window)
}

/// Restores the window's pages from the session, skipping those not registered.
pub(super) fn restore(cx: &mut App, window: WindowId, ids: Vec<String>, selected: Option<String>) {
    restore_pages(cx, window, ids, selected, true);
}

fn restore_pages(
    cx: &mut App,
    window: WindowId,
    ids: Vec<String>,
    selected: Option<String>,
    session: bool,
) {
    // A skipped selection falls back to its nearest surviving left neighbour.
    let selected = selected.and_then(|selected| {
        ids.iter()
            .position(|id| id == &selected)
            .and_then(|at| {
                ids[..=at]
                    .iter()
                    .rev()
                    .find(|id| registered(cx, id).is_some())
            })
            .cloned()
    });
    let ids: Vec<_> = ids
        .into_iter()
        .filter(|id| {
            let known = registered(cx, id).is_some();
            if !known {
                tracing::info!(page = id, "remembered page is not registered");
            }
            known
        })
        .collect();
    let selected = selected.or_else(|| ids.last().cloned());
    let _group = tracing::info_span!(
        "page-select",
        page = selected.as_deref().unwrap_or("root"),
        via = "restore"
    )
    .entered();
    window_pages(cx, window).stack.clear();
    for id in ids {
        let span = session
            .then(|| registered(cx, &id).and_then(|page| page.page.restore_span.clone()))
            .flatten()
            .map(|span| span());
        let _group = span.as_ref().map(tracing::Span::enter);
        window_pages(cx, window).stack.push(id);
        tracing::debug!("restored page tab");
    }
    let pages = window_pages(cx, window);
    pages.selected = selected;
    pages.reveal_selection = true;
    pages.transition = Some(Transition {
        recorded: None,
        from: None,
        explicit: false,
        follows: true,
    });
}

pub(super) fn forget(cx: &mut App, window: WindowId) {
    let pages = cx.default_global::<PageRegistry>().windows.remove(&window);
    drop(pages);
}

/// The showing page's view and title, its view created the first time it
/// shows in the window.
pub(super) fn body(window: &mut Window, cx: &mut App) -> Option<(AnyView, SharedString)> {
    let window_id = window.window_handle().window_id();
    let id = top(cx, window_id)?;
    let (title, factory) = {
        let page = registered(cx, &id)?;
        (page.page.label(cx), page.factory.clone())
    };
    if let Some(view) = window_pages(cx, window_id).views.get(&id).cloned() {
        return Some((view, title));
    }
    let view = factory(window, cx);
    window_pages(cx, window_id).views.insert(id, view.clone());
    Some((view, title))
}

/// The focus handle tracked around the showing page.
pub(super) fn container(cx: &mut App, window: WindowId) -> FocusHandle {
    let pages = window_pages(cx, window);
    if let Some(container) = &pages.container {
        return container.clone();
    }
    let container = cx.focus_handle();
    window_pages(cx, window).container = Some(container.clone());
    container
}

/// Whether a focus move waits for the body's next draw.
pub(super) fn transition_due(cx: &App, window: WindowId) -> bool {
    cx.try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window))
        .is_some_and(|pages| pages.transition.is_some())
}

/// Remembers body focus independently of later page-selection decisions.
pub(super) fn track_focus(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(body) = side_bars::region_focus(cx, id, 3) else {
        return;
    };
    if window_pages(cx, id).focus_subscriptions.is_empty() {
        let enter = window.on_focus_in(&body, cx, move |window, cx| {
            remember_focus(window, cx);
        });
        let leave = window.on_focus_out(&body, cx, move |event, _, cx| {
            let pages = window_pages(cx, id);
            if let Some(owner) = pages.focus_owner.take() {
                if let Some(owner) = owner {
                    pages.focus.insert(owner, event.blurred);
                } else {
                    pages.root_focus = Some(event.blurred);
                }
            }
        });
        window_pages(cx, id).focus_subscriptions = vec![enter, leave];
    }
    remember_focus(window, cx);
}

/// The last control of the current body, if it is still drawn there.
pub(super) fn remembered_body_focus(window: &Window, cx: &App) -> Option<FocusHandle> {
    let id = window.window_handle().window_id();
    let body = side_bars::region_focus(cx, id, 3)?;
    let pages = cx.try_global::<PageRegistry>()?.windows.get(&id)?;
    let handle = match top(cx, id) {
        Some(page) => pages.focus.get(&page)?,
        None => pages.root_focus.as_ref()?,
    }
    .upgrade()?;
    body.contains(&handle, window).then_some(handle)
}

fn remember_focus(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(body) = side_bars::region_focus(cx, id, 3) else {
        return;
    };
    let Some(focused) = window
        .focused(cx)
        .filter(|focus| focus != &body && body.contains(focus, window))
    else {
        return;
    };
    if transition_due(cx, id) {
        return;
    }
    let owner = top(cx, id);
    let pages = window_pages(cx, id);
    pages.focus_owner = Some(owner.clone());
    if let Some(owner) = owner {
        pages.focus.insert(owner, focused.downgrade());
    } else {
        pages.root_focus = Some(focused.downgrade());
    }
}

/// Starts the batch of page operations that ends at the body's next draw,
/// unless one is already started: its focus and its page are the ones that
/// count.
fn begin_transition(window: &Window, cx: &mut App, window_id: WindowId) {
    if window_pages(cx, window_id).transition.is_some() {
        return;
    }
    let modal = has_modal(window, cx);
    let focused = window.focused(cx);
    let from = top(cx, window_id);
    let follows = !modal && focus_in_body(window, cx, window_id, focused.as_ref(), from.is_none());
    let remembered = focused.as_ref().filter(|focus| {
        !window
            .root::<Shell>()
            .flatten()
            .is_some_and(|shell| shell.read(cx).handle == **focus)
    });
    let pages = window_pages(cx, window_id);
    if follows
        && let Some(from) = &from
        && let Some(focused) = remembered
    {
        pages.focus.insert(from.clone(), focused.downgrade());
    }
    if from.is_none()
        && follows
        && let Some(focused) = remembered
    {
        // The root remembers its exact focused handle as a page covers it.
        pages.root_focus = Some(focused.downgrade());
    }
    pages.transition = Some(Transition {
        recorded: focused,
        from,
        explicit: false,
        follows,
    });
}

/// Moves the focus as the batch of page operations asks, once the body shows
/// its change: into the page now on top, or back to the root. Nothing moves if
/// the same page shows as before, if the focus was elsewhere, while a modal is
/// open, or when the focus was changed on purpose since.
pub(super) fn run_transition(window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    let window_id = window.window_handle().window_id();
    let Some(transition) = window_pages(cx, window_id).transition.take() else {
        return;
    };
    let to = top(cx, window_id);
    let root_focus = if to.is_none() {
        window_pages(cx, window_id).root_focus.clone()
    } else {
        None
    };
    let _group = tracing::debug_span!(
        "page-focus",
        from = transition.from.as_deref().unwrap_or("root"),
        to = to.as_deref().unwrap_or("root")
    )
    .entered();
    if (to == transition.from && !transition.explicit) || !transition.follows {
        tracing::debug!("the focus stays");
        return;
    }
    if has_modal(window, cx) {
        tracing::debug!("a modal keeps the focus");
        return;
    }
    let fallback = window
        .root::<Shell>()
        .flatten()
        .map(|shell| shell.read(cx).handle.clone());
    let focused = window.focused(cx);
    // The shell's fallback after the old body went away is not a choice.
    // TODO(window-bars): an explicit blur in the same update as a page operation is treated like the shell's fallback and the page transition still runs. Tell them apart once GPUI reports why the focus was lost.
    // https://github.com/Riso-platform-factory/YARD/issues/77
    if focused.is_some() && focused != transition.recorded && focused != fallback {
        tracing::debug!("the focus was moved on purpose");
        return;
    }
    if let Some(to) = &to {
        let remembered = window_pages(cx, window_id)
            .focus
            .get(to)
            .and_then(|handle| handle.upgrade());
        let container = container(cx, window_id);
        if let Some(handle) = remembered.filter(|handle| container.contains(handle, window)) {
            handle.focus(window, cx);
            remember_focus(window, cx);
            return;
        }
        // The wrapper only starts the search: it never keeps the focus.
        container.focus(window, cx);
        window.focus_next(cx);
        let inside = window
            .focused(cx)
            .is_some_and(|focused| focused != container && container.contains(&focused, window));
        if !inside {
            window.blur(cx);
        }
        remember_focus(window, cx);
        tracing::debug!(inside, "focus moved into the page");
        return;
    }
    let body = side_bars::region_focus(cx, window_id, 3);
    let handle = root_focus
        .and_then(|handle| handle.upgrade())
        .filter(|handle| {
            body.as_ref()
                .is_some_and(|body| body.contains(handle, window))
        });
    if let Some(handle) = handle {
        handle.focus(window, cx);
    } else if let Some(body) = body {
        body.focus(window, cx);
        window.focus_next(cx);
        if !window
            .focused(cx)
            .is_some_and(|focus| focus != body && body.contains(&focus, window))
        {
            if let Some(fallback) = fallback {
                fallback.focus(window, cx);
            } else {
                window.blur(cx);
            }
        }
    } else if let Some(fallback) = fallback {
        fallback.focus(window, cx);
    } else {
        window.blur(cx);
    }
    remember_focus(window, cx);
    tracing::debug!("focus restored in the root");
}

/// Whether `focused` is in the body: the root's tree when it shows, else the
/// showing page. Nothing focused counts as in the body.
fn focus_in_body(
    window: &Window,
    cx: &mut App,
    window_id: WindowId,
    focused: Option<&FocusHandle>,
    root_shows: bool,
) -> bool {
    let Some(focused) = focused else {
        return true;
    };
    // The shell receives focus after an explicit blur; it represents no
    // focused control, so closing a page still restores the body's control.
    if window
        .root::<Shell>()
        .flatten()
        .is_some_and(|shell| shell.read(cx).handle == *focused)
    {
        return true;
    }

    if root_shows {
        focused_node(window, cx).is_some()
    } else {
        let container = container(cx, window_id);
        focused != &container && container.contains(focused, window)
    }
}

/// The showing page's title.
pub(super) fn title(cx: &App, window: WindowId) -> Option<SharedString> {
    Some(registered(cx, &top(cx, window)?)?.page.label(cx))
}

/// The showing page's claim on a bar's middle, if any.
pub(super) fn claim(cx: &App, window: WindowId, title: bool) -> Option<Zone> {
    let id = top(cx, window)?;
    let bars = cx
        .try_global::<PageRegistry>()?
        .windows
        .get(&window)?
        .claims
        .get(&id)?;
    if title { None } else { bars.status.clone() }
}

fn generation(cx: &App, window: WindowId, page: &str) -> u64 {
    cx.try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window))
        .and_then(|pages| pages.generations.get(page).copied())
        .unwrap_or_default()
}

/// The item `id` of the showing page's current claim `claim`, with the page's extension.
pub(super) fn claimed_item(
    cx: &App,
    window: WindowId,
    page: &str,
    number: u64,
    title: bool,
    id: &str,
) -> Option<(String, Item)> {
    let top = top(cx, window)?;
    if top != page || generation(cx, window, page) != number {
        return None;
    }
    let owner = registered(cx, &top)?.owner.clone();
    claim(cx, window, title)
        .and_then(|zone| match zone.0 {
            ZoneKind::Items(items) => items.into_iter().find(|item| item.id() == id),
            ZoneKind::Tabs(_) => None,
        })
        .map(|item| (owner, item))
}

/// The element that fills a bar's middle for the showing page's claim.
pub(super) fn zone_element(window: &Window, cx: &mut App, zone: Zone, title: bool) -> AnyElement {
    let window_id = window.window_handle().window_id();
    let selector = if title {
        "page-tabs"
    } else {
        "yard-status-zone"
    };
    tracing::trace!(zone = selector, "rendering page zone");
    let mut reveal = None;
    let content = match zone.0 {
        ZoneKind::Tabs(tabs) => {
            let page = if title {
                String::new()
            } else {
                top(cx, window_id).unwrap_or_default()
            };
            let scroll = window_pages(cx, window_id)
                .scroll
                .entry((page, title))
                .or_default()
                .clone();
            let Tabs {
                tabs,
                selected,
                on_select,
                on_close,
            } = tabs;
            if title && window_pages(cx, window_id).reveal_selection {
                let index = tabs
                    .iter()
                    .position(|tab| Some(&tab.id) == selected.as_ref())
                    .unwrap_or(0);
                scroll.scroll_to_item(index);
                window_pages(cx, window_id).reveal_selection = false;
            }
            if title {
                let index = tabs
                    .iter()
                    .position(|tab| Some(&tab.id) == selected.as_ref())
                    .unwrap_or(0);
                reveal = Some((scroll.clone(), index));
            }
            let tabs = tabs
                .into_iter()
                .map(|tab| {
                    let id = tab.id.clone();
                    let selector_id = if title {
                        match PageIdentity::from_tab(&id) {
                            PageIdentity::Root => root_id(cx),
                            PageIdentity::Page(id) => id,
                        }
                    } else {
                        id.to_string()
                    };
                    let close_label = yard_i18n::t_with(
                        cx,
                        "yard_shell.close_named_page",
                        &[("title", tab.label.as_ref())],
                    );
                    let mut element = yard_ui::Tab::new(format!("yard-tab-{id}"), tab.label)
                        .selected(selected.as_ref() == Some(&id))
                        .debug_selectors(
                            if title {
                                format!("page-tab:{selector_id}")
                            } else {
                                format!("yard-tab-{id}")
                            },
                            if title {
                                format!("page-tab-close:{selector_id}")
                            } else {
                                format!("yard-tab-close-{id}")
                            },
                        );
                    // In the title bar a tab is a control; the zone's blank
                    // space stays caption space.
                    if title {
                        element = element
                            .caption_control()
                            .close_label(close_label)
                            .show_close_when_selected();
                    }
                    // The callbacks run in their own window's scope.
                    if let Some(on_select) = on_select.clone() {
                        let id = id.clone();
                        element = element.on_click(move |window, cx| {
                            let _scope = window_scope(window, cx);
                            on_select(&id, window, cx)
                        });
                    }
                    if tab.closable {
                        let on_close = on_close.clone();
                        element = element.on_close(move |window, cx| {
                            let _scope = window_scope(window, cx);
                            if let Some(on_close) = &on_close {
                                on_close(&id, window, cx);
                            }
                        });
                    }
                    element
                })
                .collect();
            let mut bar = yard_ui::TabBar::new(format!("{selector}-tabs"))
                .track_scroll(&scroll)
                .tabs(tabs);
            if title {
                bar = bar
                    .transparent_background()
                    .aria_label(yard_i18n::t(cx, "yard_shell.pages"));
            }
            bar.into_any_element()
        }
        ZoneKind::Items(items) => {
            let page = top(cx, window_id).unwrap_or_default();
            let claim = generation(cx, window_id, &page);
            yard_ui::h_flex()
                .h_full()
                .gap_1()
                .children(items::zone_elements(cx, &page, claim, title, items))
                .into_any_element()
        }
    };
    yard_ui::h_flex()
        .when_some(reveal, |zone, (scroll, index)| {
            zone.on_children_prepainted(move |bounds, window, cx| {
                let Some(bounds) = bounds.first().copied() else {
                    return;
                };
                let pages = window_pages(cx, window_id);
                let selected_width = scroll
                    .bounds_for_item(index)
                    .map_or(Pixels::ZERO, |bounds| bounds.size.width);
                let width_changed = pages.strip_min_width != selected_width;
                pages.strip_min_width = selected_width;
                if width_changed {
                    super::side_bars::redraw_bars(window, cx);
                }
                let pages = window_pages(cx, window_id);
                if pages.strip_bounds != Some(bounds) {
                    pages.strip_bounds = Some(bounds);
                    scroll.scroll_to_item(index);
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                    });
                }
            })
        })
        .id(selector)
        .debug_selector(move || selector.into())
        .size_full()
        .min_w_0()
        .overflow_hidden()
        .child(content)
        .into_any_element()
}

/// Whether a page shows over the root: layout actions then refuse.
pub(super) fn refuses_layout_actions(window: &Window, cx: &App) -> bool {
    let showing = top(cx, window.window_handle().window_id());
    if let Some(page) = &showing {
        tracing::info!(page, reason = "a page shows over the root", "refused");
    }
    showing.is_some()
}

fn changed(window: &mut Window, cx: &mut App) {
    crate::session::layout_changed(cx);
    side_bars::redraw_bars(window, cx);
    window.refresh();
}

impl Extension {
    /// Registers a page and its per-window view factory.
    pub fn register_page(
        &self,
        cx: &mut App,
        page: Page,
        factory: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) {
        let _group =
            tracing::info_span!("page-register", extension = self.name, id = page.id).entered();
        let registry = cx.default_global::<PageRegistry>();
        if let Some(existing) = registry.pages.get(&page.id)
            && existing.owner != self.name
        {
            let owner = existing.owner.clone();
            tracing::error!(owner, "page id already registered");
            log::error!("page {:?} is already registered by {owner}", page.id);
            return;
        }
        let id = page.id.clone();
        let replaced = registry
            .pages
            .insert(
                id.clone(),
                RegisteredPage {
                    owner: self.name.clone(),
                    page,
                    factory: Rc::new(factory),
                },
            )
            .is_some();
        if replaced {
            // The new factory builds the page's view from now on, with no claim
            // until the page sets one; every window showing it draws again.
            let mut showing = Vec::new();
            for (window, pages) in &mut registry.windows {
                pages.views.remove(&id);
                pages.claims.remove(&id);
                *pages.generations.entry(id.clone()).or_default() += 1;
                if pages.stack.contains(&id) {
                    showing.push(*window);
                }
            }
            for window in &showing {
                items::forget_page_items(cx, *window, &id);
            }
            cx.defer(move |cx| {
                for handle in cx.windows() {
                    if showing.contains(&handle.window_id()) {
                        let _ = handle.update(cx, |_, window, cx| {
                            side_bars::redraw_bars(window, cx);
                            window.refresh();
                        });
                    }
                }
            });
            tracing::debug!("registered again");
        } else {
            tracing::debug!("registered");
        }
    }

    /// The extension's page `id`, if registered and its own.
    fn own_page(&self, cx: &App, id: &str) -> bool {
        match registered(cx, id) {
            None => {
                tracing::info!(reason = "no such page", "refused");
                false
            }
            Some(page) if page.owner != self.name => {
                tracing::info!(
                    owner = page.owner,
                    reason = "another extension's page",
                    "refused"
                );
                false
            }
            Some(_) => true,
        }
    }

    /// Opens a tab after the selected one, or selects its existing tab.
    pub fn open_page(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _scope = window_scope(window, cx);
        let _group = tracing::info_span!("page-open", page = id).entered();
        if !self.own_page(cx, id) {
            return;
        }
        let window_id = window.window_handle().window_id();
        if window_pages(cx, window_id).closing_session.is_some() {
            tracing::info!(reason = "window is closing", "refused");
            return;
        }
        begin_transition(window, cx, window_id);
        // The page's view is built when it opens, once per window.
        if !window_pages(cx, window_id).views.contains_key(id)
            && let Some(factory) = registered(cx, id).map(|page| page.factory.clone())
        {
            let view = factory(window, cx);
            window_pages(cx, window_id).views.insert(id.into(), view);
        }
        let pages = window_pages(cx, window_id);
        if !pages.stack.iter().any(|open| open == id) {
            let at = pages
                .selected
                .as_ref()
                .and_then(|id| pages.stack.iter().position(|open| open == id))
                .map_or(0, |at| at + 1);
            pages.stack.insert(at, id.into());
        }
        select(window, cx, Some(id.into()), "open");
        tracing::debug!("opened");
        changed(window, cx);
    }

    /// Moves focus into an owned, selected page after its next draw.
    /// Restores its remembered control, or finds its first focusable control.
    pub fn focus_page(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _group = tracing::debug_span!("page-focus-request", page = id).entered();
        let _scope = window_scope(window, cx);
        let window_id = window.window_handle().window_id();
        if !self.own_page(cx, id)
            || top(cx, window_id).as_deref() != Some(id)
            || has_modal(window, cx)
        {
            return;
        }
        window_pages(cx, window_id).transition = Some(Transition {
            recorded: window.focused(cx),
            from: Some(id.into()),
            explicit: true,
            follows: true,
        });
        changed(window, cx);
    }

    /// Closes a tab, returning to its previous selection when it was selected.
    pub fn close_page(&self, window: &mut Window, cx: &mut App, id: &str) {
        let _scope = window_scope(window, cx);
        let identity = if registered(cx, id).is_none() && id == root_id(cx) {
            PageIdentity::Root
        } else {
            PageIdentity::Page(id.into())
        };
        close(window, cx, identity, "close", Some(self));
    }

    /// Sets the selected page's status bar claim in this window.
    /// `PageBars::new()` releases the claim.
    pub fn set_page_bars(&self, window: &mut Window, cx: &mut App, id: &str, bars: PageBars) {
        let _scope = window_scope(window, cx);
        let _group = tracing::info_span!(
            "page-bars",
            page = id,
            status_bar = kind(bars.status.as_ref())
        )
        .entered();
        if !self.own_page(cx, id) {
            return;
        }
        let bars = PageBars {
            status: bars
                .status
                .map(|zone| zone_items(zone, Bar::Status(Side::Center))),
        };
        let window_id = window.window_handle().window_id();
        // The old claim's items go with it: their popups, bounds, and focus.
        items::forget_page_items(cx, window_id, id);
        let pages = window_pages(cx, window_id);
        *pages.generations.entry(id.into()).or_default() += 1;
        pages.claims.insert(id.into(), bars);
        if pages.selected.as_deref() != Some(id) {
            tracing::debug!("kept until the page shows");
        } else {
            tracing::debug!("claimed");
        }
        changed(window, cx);
    }
}

/// A page's items go in the bar of their zone, whatever their placement says.
fn zone_items(zone: Zone, bar: Bar) -> Zone {
    match zone.0 {
        ZoneKind::Items(items) => Zone(ZoneKind::Items(
            items
                .into_iter()
                .map(|item| item.at(bar.clone()))
                .filter(|item| match item.problem() {
                    Some(reason) => {
                        tracing::info!(id = item.id(), reason, "page item left out");
                        false
                    }
                    None => true,
                })
                .collect(),
        )),
        tabs => Zone(tabs),
    }
}

/// Whether the named page currently occupies this window's body.
pub fn page_is_visible(window: &Window, cx: &App, id: &str) -> bool {
    cx.try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window.window_handle().window_id()))
        .and_then(|pages| pages.selected.as_deref())
        .is_some_and(|page| page == id)
}

#[derive(Clone)]
enum PageIdentity {
    Root,
    Page(String),
}
impl PageIdentity {
    fn tab_id(&self) -> String {
        match self {
            Self::Root => "root".into(),
            Self::Page(id) => format!("page:{id}"),
        }
    }
    fn from_tab(id: &str) -> Self {
        match id.strip_prefix("page:") {
            Some(id) => Self::Page(id.into()),
            None => Self::Root,
        }
    }
}

fn root_id(cx: &App) -> String {
    window_state(cx)
        .borrow()
        .extension_root
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| "root".into())
}

pub(crate) fn selected(cx: &App, window: WindowId) -> Option<String> {
    if let Some(closed) = cx
        .try_global::<PageRegistry>()
        .and_then(|registry| registry.windows.get(&window))
        .and_then(|pages| pages.closing_session.as_ref())
    {
        return closed.selected.clone();
    }
    top(cx, window)
}

fn select(window: &mut Window, cx: &mut App, id: Option<String>, via: &str) {
    let _scope = window_scope(window, cx);
    let page = id.clone().unwrap_or_else(|| root_id(cx));
    let _group = tracing::info_span!("page-select", page, via).entered();
    let window_id = window.window_handle().window_id();
    begin_transition(window, cx, window_id);
    let pages = window_pages(cx, window_id);
    if pages.selected != id {
        pages.previous.insert(id.clone(), pages.selected.clone());
        pages.selected = id;
    }
    pages.reveal_selection = true;
    tracing::debug!("selected");
    changed(window, cx);
}

fn close(
    window: &mut Window,
    cx: &mut App,
    identity: PageIdentity,
    via: &str,
    owner: Option<&Extension>,
) {
    let _scope = window_scope(window, cx);
    let page = match &identity {
        PageIdentity::Root => root_id(cx),
        PageIdentity::Page(id) => id.clone(),
    };
    let _group = tracing::info_span!("page-close", page, via).entered();
    let PageIdentity::Page(id) = identity else {
        tracing::info!(reason = "the root cannot be closed", "refused");
        return;
    };
    let id = id.as_str();
    if let Some(owner) = owner
        && !owner.own_page(cx, id)
    {
        return;
    }
    let window_id = window.window_handle().window_id();
    let Some(at) = stack(cx, window_id).iter().position(|open| open == id) else {
        tracing::info!(reason = "root or page is not open", "refused");
        return;
    };
    if top(cx, window_id).as_deref() == Some(id) {
        let pages = window_pages(cx, window_id);
        let next = match pages.previous.get(&Some(id.to_string())) {
            Some(Some(previous)) if pages.stack.contains(previous) => Some(previous.clone()),
            _ => at
                .checked_sub(1)
                .or_else(|| (at + 1 < pages.stack.len()).then_some(at + 1))
                .map(|next| pages.stack[next].clone()),
        };
        if next.is_some() {
            select(window, cx, next, "close");
        } else {
            begin_transition(window, cx, window_id);
            window_pages(cx, window_id).selected = None;
            tracing::debug!("root shown");
        }
    }
    window_pages(cx, window_id).stack.retain(|open| open != id);
    if let Some(callback) = registered(cx, id).and_then(|page| page.page.on_close.clone()) {
        callback(PageClose::Tab, window, cx);
    }
    window_pages(cx, window_id).reveal_selection = true;
    tracing::debug!("closed");
    changed(window, cx);
}

pub(crate) fn close_all_windows(cx: &mut App) {
    for handle in cx.windows() {
        if let Err(error) = handle.update(cx, |_, window, cx| {
            close_window_with_reason(window, cx, PageClose::Quit)
        }) {
            log::warn!("could not close window pages on quit: {error}");
        }
    }
}

pub(crate) fn close_window(window: &mut Window, cx: &mut App) {
    close_window_with_reason(window, cx, PageClose::Window);
}

fn close_window_with_reason(window: &mut Window, cx: &mut App, reason: PageClose) {
    let _scope = window_scope(window, cx);
    let id = window.window_handle().window_id();
    let open = stack(cx, id);
    let pages = window_pages(cx, id);
    if pages.closing_session.is_some() {
        return;
    }
    pages.closing_session = Some(ClosedPages {
        stack: std::mem::take(&mut pages.stack),
        selected: pages.selected.take(),
    });
    for page in open {
        if let Some(callback) = registered(cx, &page).and_then(|page| page.page.on_close.clone()) {
            callback(reason, window, cx);
        }
    }
}

pub(super) fn close_selected(window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    if has_modal(window, cx) {
        tracing::info!("modal keeps page keys");
        return;
    }
    let identity = top(cx, window.window_handle().window_id())
        .map(PageIdentity::Page)
        .unwrap_or(PageIdentity::Root);
    close(window, cx, identity, "key", None);
}

pub(super) fn adjacent(window: &mut Window, cx: &mut App, forward: bool) {
    let _scope = window_scope(window, cx);
    if has_modal(window, cx) {
        tracing::info!("modal keeps page keys");
        return;
    }
    let window_id = window.window_handle().window_id();
    let ids: Vec<_> = stack(cx, window_id).into_iter().map(Some).collect();
    if ids.is_empty() {
        return;
    }
    let at = ids
        .iter()
        .position(|id| *id == top(cx, window_id))
        .unwrap_or(0);
    let next = if forward {
        (at + 1) % ids.len()
    } else {
        (at + ids.len() - 1) % ids.len()
    };
    select(window, cx, ids[next].clone(), "key");
}

pub(super) fn page_tabs(window: &Window, cx: &mut App) -> AnyElement {
    let window_id = window.window_handle().window_id();
    let selected = top(cx, window_id)
        .map(PageIdentity::Page)
        .unwrap_or(PageIdentity::Root)
        .tab_id();
    let entries = stack(cx, window_id).into_iter().filter_map(|id| {
        Some(
            Tab::new(
                PageIdentity::Page(id.clone()).tab_id(),
                registered(cx, &id)?.page.label(cx),
            )
            .closable(),
        )
    });
    let tabs = Tabs::new(entries)
        .selected(selected)
        .on_select(|id, window, cx| {
            let selected = match PageIdentity::from_tab(id) {
                PageIdentity::Root => None,
                PageIdentity::Page(id) => Some(id),
            };
            let via = if window.last_input_was_keyboard() {
                "key"
            } else {
                "click"
            };
            select(window, cx, selected, via);
        })
        .on_close(|id, window, cx| close(window, cx, PageIdentity::from_tab(id), "click", None));
    zone_element(window, cx, Zone::from(tabs), true)
}

pub(super) fn page_tabs_min_width(window: &Window, cx: &mut App) -> Pixels {
    window_pages(cx, window.window_handle().window_id()).strip_min_width
}
