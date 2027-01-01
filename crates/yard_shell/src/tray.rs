#[cfg(any(test, feature = "test-support"))]
use std::sync::{Arc, Mutex};
use std::{collections::BTreeMap, fmt, io::Cursor, rc::Rc};

use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    Action, AnyWindowHandle, App, Context, Global, MenuItem, SharedString, Subscription, Window,
    WindowId,
};
use image::{ImageFormat, ImageReader, Limits};

use crate::{Extension, Shell};

#[cfg(target_os = "macos")]
#[path = "tray/macos.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "tray/windows.rs"]
mod platform;

pub struct Tray {
    icon: TrayIcon,
    tooltip: Option<SharedString>,
    menu: Vec<MenuItem>,
}

impl Tray {
    pub fn new(icon: TrayIcon) -> Self {
        Self {
            icon,
            tooltip: None,
            menu: Vec::new(),
        }
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn menu(mut self, menu: Vec<MenuItem>) -> Self {
        self.menu = menu;
        self
    }
}

pub struct TrayIcon {
    png: Vec<u8>,
    template: bool,
}

impl TrayIcon {
    pub fn png(bytes: impl AsRef<[u8]>) -> Self {
        Self {
            png: bytes.as_ref().to_vec(),
            template: false,
        }
    }

    pub fn template(mut self, template: bool) -> Self {
        self.template = template;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayStatus {
    Shown,
    Waiting,
    Failed,
}

impl fmt::Display for TrayStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shown => "shown",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayError {
    AlreadyOwned,
    InvalidIcon,
    Unavailable,
    Failed,
}

impl fmt::Display for TrayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AlreadyOwned => "another extension owns the tray icon",
            Self::InvalidIcon => "tray icon is not a valid PNG",
            Self::Unavailable => "no tray on this desktop",
            Self::Failed => "tray icon failed",
        })
    }
}

impl std::error::Error for TrayError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayMenuItemSnapshot {
    Action {
        label: String,
        action_name: String,
        checked: bool,
        disabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        disabled: bool,
        items: Vec<TrayMenuItemSnapshot>,
    },
}

#[derive(Clone)]
pub struct TrayBackend {
    kind: BackendKind,
}

#[derive(Clone)]
enum BackendKind {
    System(String),
    #[cfg(any(test, feature = "test-support"))]
    Memory(Arc<Mutex<Memory>>),
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct Memory {
    current: Option<MemoryItem>,
    next_error: Option<TrayError>,
}

#[cfg(any(test, feature = "test-support"))]
struct MemoryItem {
    size: (u32, u32),
    template: bool,
    tooltip: Option<String>,
    menu: Vec<TrayMenuItemSnapshot>,
    events: Events,
}

#[derive(Clone)]
struct Events {
    icon_id: u64,
    revision: u64,
    sender: mpsc::UnboundedSender<(u64, u64, Event)>,
}

enum Event {
    Activate,
    Menu(Vec<usize>, Option<gpui::AnyWindowHandle>),
    Status {
        status: TrayStatus,
        reason: Option<String>,
        no_watcher: bool,
    },
    #[cfg(windows)]
    OpenMenu {
        tray: isize,
        active: isize,
        position: (i32, i32),
    },
}

impl Events {
    fn send(&self, event: Event) {
        // Fails only when the event receiver has gone.
        self.sender
            .unbounded_send((self.icon_id, self.revision, event))
            .ok();
    }

    fn send_status(&self, status: TrayStatus, reason: Option<String>, no_watcher: bool) {
        self.send(Event::Status {
            status,
            reason,
            no_watcher,
        });
    }
}

impl TrayBackend {
    pub fn system(product_name: &str) -> Self {
        Self {
            kind: BackendKind::System(product_name.into()),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl TrayBackend {
    pub fn memory() -> Self {
        Self {
            kind: BackendKind::Memory(Arc::default()),
        }
    }

    pub fn fail_next(&self, error: TrayError) {
        if let BackendKind::Memory(memory) = &self.kind {
            memory.lock().unwrap().next_error = Some(error);
        }
    }

    pub fn simulate_activate(&self) {
        self.with_item(|item| item.events.send(Event::Activate));
    }

    /// Selects a path of zero-based indices into the recorded menu.
    pub fn simulate_menu(&self, path: &[usize]) {
        self.with_item(|item| item.events.send(Event::Menu(path.to_vec(), None)));
    }

    /// Delivers a status change for the current icon through the status path.
    pub fn simulate_status(&self, status: TrayStatus) {
        self.with_item(|item| item.events.send_status(status, None, false));
    }

    /// Returns the current icon's (width, height) in pixels.
    pub fn icon_size(&self) -> Option<(u32, u32)> {
        self.with_item(|item| item.size)
    }

    pub fn icon_template(&self) -> Option<bool> {
        self.with_item(|item| item.template)
    }

    pub fn tooltip(&self) -> Option<String> {
        self.with_item(|item| item.tooltip.clone()).flatten()
    }

    pub fn menu_snapshot(&self) -> Vec<TrayMenuItemSnapshot> {
        self.with_item(|item| item.menu.clone()).unwrap_or_default()
    }

    fn with_item<T>(&self, read: impl FnOnce(&MemoryItem) -> T) -> Option<T> {
        match &self.kind {
            BackendKind::Memory(memory) => memory.lock().unwrap().current.as_ref().map(read),
            BackendKind::System(_) => None,
        }
    }
}

type Handler = Rc<dyn Fn(&mut App)>;
type StatusHandler = Rc<dyn Fn(TrayStatus, &mut App)>;
type MenuActions = BTreeMap<Vec<usize>, Box<dyn Action>>;

#[derive(Default)]
struct Handlers {
    activate: Option<Handler>,
    status: Option<StatusHandler>,
}

#[derive(Default)]
struct TrayState {
    backend: Option<TrayBackend>,
    sender: Option<mpsc::UnboundedSender<(u64, u64, Event)>>,
    delivery: Option<gpui::Task<()>>,
    missing_logged: bool,
    shutting_down: bool,
    next_icon_id: u64,
    revision: u64,
    shown: Option<Shown>,
    handlers: BTreeMap<String, Handlers>,
    window_observers: BTreeMap<WindowId, Subscription>,
    activation_history: Vec<AnyWindowHandle>,
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    native: Option<platform::NativeTray>,
}

struct Shown {
    owner: String,
    icon_id: u64,
    revision: u64,
    status: TrayStatus,
    // Tracks the last status delivered to handlers so the first non-Waiting status fires once.
    reported_status: Option<TrayStatus>,
    no_watcher_logged: bool,
    actions: MenuActions,
}

impl Global for TrayState {}

impl TrayState {
    fn clear(&mut self) -> Option<gpui::Task<()>> {
        self.shown.take()?;
        #[cfg(any(test, feature = "test-support"))]
        if let Some(TrayBackend {
            kind: BackendKind::Memory(memory),
        }) = &self.backend
        {
            memory.lock().unwrap().current = None;
        }
        #[cfg(target_os = "linux")]
        {
            self.native.take().and_then(platform::NativeTray::shutdown)
        }
        #[cfg(not(target_os = "linux"))]
        {
            #[cfg(any(target_os = "macos", windows))]
            drop(self.native.take());
            None
        }
    }

    fn show(
        &mut self,
        owner: &str,
        tray: Tray,
        #[cfg(target_os = "linux")] executor: &gpui::BackgroundExecutor,
    ) -> Result<(), TrayError> {
        if self.shutting_down {
            return Err(TrayError::Unavailable);
        }
        let Some(backend) = &self.backend else {
            if !std::mem::replace(&mut self.missing_logged, true) {
                log::error!("tray backend has not been set");
            }
            return Err(TrayError::Unavailable);
        };

        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.owner != owner)
        {
            return Err(TrayError::AlreadyOwned);
        }

        let mut reader = ImageReader::with_format(Cursor::new(&tray.icon.png), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(256);
        limits.max_image_height = Some(256);
        reader.limits(limits);
        let image = reader.decode().map_err(|_| TrayError::InvalidIcon)?;
        let mut actions = BTreeMap::new();
        let menu = snapshot(tray.menu, &mut Vec::new(), true, &mut actions);
        let icon_id = self
            .shown
            .as_ref()
            .map_or(self.next_icon_id + 1, |shown| shown.icon_id);
        let revision = self.revision + 1;
        let events = Events {
            icon_id,
            revision,
            sender: self
                .sender
                .as_ref()
                .expect("installed tray receiver")
                .clone(),
        };
        let backend_status = match &backend.kind {
            #[cfg(any(test, feature = "test-support"))]
            BackendKind::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                if let Some(error) = memory.next_error.take() {
                    return Err(error);
                }
                memory.current = Some(MemoryItem {
                    size: (image.width(), image.height()),
                    template: tray.icon.template,
                    tooltip: tray.tooltip.map(|text| text.to_string()),
                    menu,
                    events: events.clone(),
                });
                TrayStatus::Shown
            }
            BackendKind::System(product) => {
                let tooltip = tray.tooltip.as_deref().unwrap_or(product);
                #[cfg(any(target_os = "macos", target_os = "linux", windows))]
                {
                    platform::NativeTray::set(
                        &mut self.native,
                        product,
                        tooltip,
                        &tray.icon,
                        &image,
                        &menu,
                        events.clone(),
                        #[cfg(target_os = "linux")]
                        executor,
                    )?;
                    if cfg!(target_os = "linux") {
                        TrayStatus::Waiting
                    } else {
                        TrayStatus::Shown
                    }
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
                {
                    let _ = tooltip;
                    return Err(TrayError::Unavailable);
                }
            }
        };
        self.next_icon_id = self.next_icon_id.max(icon_id);
        self.revision = revision;
        let (status, reported_status, no_watcher_logged, notify_status) = match &self.shown {
            Some(previous) => {
                let retrying = previous.status == TrayStatus::Failed;
                let status = if retrying {
                    backend_status
                } else {
                    previous.status
                };
                (
                    status,
                    previous.reported_status,
                    previous.no_watcher_logged,
                    retrying.then_some(status),
                )
            }
            None => (
                backend_status,
                None,
                false,
                (backend_status != TrayStatus::Waiting).then_some(backend_status),
            ),
        };
        self.shown = Some(Shown {
            owner: owner.into(),
            icon_id,
            revision,
            status,
            reported_status,
            no_watcher_logged,
            actions,
        });
        if let Some(status) = notify_status {
            events.send_status(status, None, false);
        }
        Ok(())
    }
}

impl Drop for TrayState {
    fn drop(&mut self) {
        if let Some(task) = self.clear() {
            task.detach();
        }
    }
}

fn remember_active_window(window: &Window, cx: &mut App) {
    if window.is_window_active() {
        let handle = window.window_handle();
        let history = &mut cx.global_mut::<TrayState>().activation_history;
        history.retain(|known| *known != handle);
        history.push(handle);
    }
}

fn observe_shell_window(window: &mut Window, cx: &mut Context<Shell>) {
    let id = window.window_handle().window_id();
    if cx.global::<TrayState>().window_observers.contains_key(&id) {
        return;
    }
    remember_active_window(window, cx);
    let observer = cx.observe_window_activation(window, |_, window, cx| {
        remember_active_window(window, cx);
    });
    cx.global_mut::<TrayState>()
        .window_observers
        .insert(id, observer);
}

pub fn set_tray_backend(cx: &mut App, backend: TrayBackend) {
    let state = cx.default_global::<TrayState>();
    if state.backend.is_some() {
        log::error!("tray backend was already set");
        return;
    }
    let (sender, mut receiver) = mpsc::unbounded();
    state.backend = Some(backend);
    state.sender = Some(sender);
    cx.observe_new::<Shell>(|_, window, cx| {
        if let Some(window) = window {
            observe_shell_window(window, cx);
        }
    })
    .detach();
    cx.on_window_closed(|cx, id| {
        let state = cx.global_mut::<TrayState>();
        state.window_observers.remove(&id);
        state
            .activation_history
            .retain(|window| window.window_id() != id);
    })
    .detach();
    // Include shells that already exist, after any current window update has finished.
    cx.defer(|cx| {
        for window in cx
            .windows()
            .iter()
            .filter_map(|window| window.downcast::<Shell>())
        {
            // Fails only when the window has gone.
            window
                .update(cx, |_, window, cx| observe_shell_window(window, cx))
                .ok();
        }
    });
    let delivery = cx.spawn(async move |cx| {
        while let Some((icon_id, revision, event)) = receiver.next().await {
            #[cfg(windows)]
            if let Event::OpenMenu {
                tray,
                active,
                position,
            } = event
            {
                let target = cx.update(|cx| platform::menu_target(active, cx));
                platform::post_menu(tray, revision, target, position);
                continue;
            }
            cx.update(|cx| deliver(icon_id, revision, event, cx));
        }
    });
    cx.global_mut::<TrayState>().delivery = Some(delivery);
    cx.on_app_quit(|cx| {
        let state = cx.default_global::<TrayState>();
        state.shutting_down = true;
        let shutdown = state.clear();
        async move {
            if let Some(task) = shutdown {
                task.await;
            }
        }
    })
    .detach();
}

impl Extension {
    pub fn set_tray(&self, tray: Tray, cx: &mut App) -> Result<(), TrayError> {
        let _group = tracing::info_span!(
            "tray-set",
            extension = self.name.as_str(),
            items = tray.menu.len()
        )
        .entered();
        #[cfg(target_os = "linux")]
        let executor = cx.background_executor().clone();
        let state = cx.default_global::<TrayState>();
        let updating = state.shown.is_some();
        let result = state.show(
            &self.name,
            tray,
            #[cfg(target_os = "linux")]
            &executor,
        );
        match result {
            Ok(()) if updating => tracing::debug!("updated"),
            Ok(()) => tracing::debug!("shown"),
            Err(error @ (TrayError::AlreadyOwned | TrayError::InvalidIcon)) => {
                tracing::info!(reason = %error, "refused");
            }
            Err(error @ (TrayError::Unavailable | TrayError::Failed)) => {
                tracing::warn!(reason = %error, "tray setup failed");
                log::warn!("tray setup for {} failed: {error}", self.name);
            }
        }
        result
    }

    pub fn remove_tray(&self, cx: &mut App) {
        let state = cx.default_global::<TrayState>();
        if state
            .shown
            .as_ref()
            .is_some_and(|shown| shown.owner == self.name)
        {
            let _group =
                tracing::info_span!("tray-remove", extension = self.name.as_str()).entered();
            if let Some(task) = state.clear() {
                task.detach();
            }
            tracing::debug!("removed");
        }
    }

    pub fn tray_status(&self, cx: &App) -> Option<TrayStatus> {
        cx.try_global::<TrayState>()
            .and_then(|state| state.shown.as_ref())
            .filter(|shown| shown.owner == self.name)
            .map(|shown| shown.status)
    }

    pub fn on_tray_activate(&self, cx: &mut App, handler: impl Fn(&mut App) + 'static) {
        let entry = cx
            .default_global::<TrayState>()
            .handlers
            .entry(self.name.clone())
            .or_default();
        if entry.activate.replace(Rc::new(handler)).is_some() {
            tracing::debug!(
                extension = self.name.as_str(),
                "replaced tray activation handler"
            );
        }
    }

    pub fn on_tray_status(&self, cx: &mut App, handler: impl Fn(TrayStatus, &mut App) + 'static) {
        let entry = cx
            .default_global::<TrayState>()
            .handlers
            .entry(self.name.clone())
            .or_default();
        if entry.status.replace(Rc::new(handler)).is_some() {
            tracing::debug!(
                extension = self.name.as_str(),
                "replaced tray status handler"
            );
        }
    }
}

fn snapshot(
    items: Vec<MenuItem>,
    path: &mut Vec<usize>,
    enabled: bool,
    actions: &mut MenuActions,
) -> Vec<TrayMenuItemSnapshot> {
    let mut menu = Vec::new();
    for item in items {
        path.push(menu.len());
        let entry = match item {
            MenuItem::Action {
                name,
                action,
                checked,
                disabled,
                ..
            } => {
                let action_name = action.name().to_string();
                if enabled && !disabled {
                    actions.insert(path.clone(), action);
                }
                Some(TrayMenuItemSnapshot::Action {
                    label: name.to_string(),
                    action_name,
                    checked,
                    disabled,
                })
            }
            MenuItem::Separator => Some(TrayMenuItemSnapshot::Separator),
            MenuItem::Submenu(submenu) => Some(TrayMenuItemSnapshot::Submenu {
                label: submenu.name.to_string(),
                disabled: submenu.disabled,
                items: snapshot(submenu.items, path, enabled && !submenu.disabled, actions),
            }),
            MenuItem::SystemMenu(menu) => {
                tracing::info!(label = menu.name.as_ref(), "unsupported tray menu item");
                None
            }
        };
        path.pop();
        menu.extend(entry);
    }
    menu
}

fn deliver_status(
    icon_id: u64,
    status: TrayStatus,
    reason: Option<String>,
    no_watcher: bool,
    cx: &mut App,
) {
    let state = cx.global_mut::<TrayState>();
    let Some(shown) = state
        .shown
        .as_mut()
        .filter(|shown| shown.icon_id == icon_id)
    else {
        return;
    };
    let warn_no_watcher = status == TrayStatus::Waiting && no_watcher && !shown.no_watcher_logged;
    if warn_no_watcher {
        shown.no_watcher_logged = true;
    }
    let changed = shown.reported_status != Some(status)
        && !(shown.reported_status.is_none() && status == TrayStatus::Waiting);
    if !changed {
        if warn_no_watcher {
            let owner = shown.owner.clone();
            tracing::warn!(extension = owner.as_str(), "no tray on this desktop yet");
            log::warn!("no tray on this desktop yet for {owner}");
        }
        return;
    }
    shown.status = status;
    shown.reported_status = Some(status);
    let owner = shown.owner.clone();
    let handler = state
        .handlers
        .get(&owner)
        .and_then(|handlers| handlers.status.clone());
    let _group =
        tracing::info_span!("tray-status", extension = owner.as_str(), status = ?status).entered();
    if warn_no_watcher {
        tracing::warn!("no tray on this desktop yet");
        log::warn!("no tray on this desktop yet for {owner}");
    } else if status == TrayStatus::Failed {
        let reason = reason.as_deref().unwrap_or("tray icon failed");
        tracing::warn!(reason, "tray icon failed");
        log::warn!("tray icon for {owner} failed: {reason}");
    }
    if let Some(handler) = handler {
        handler(status, cx);
        tracing::debug!("handled");
    } else {
        tracing::debug!("no handler");
    }
}

fn deliver(icon_id: u64, revision: u64, event: Event, cx: &mut App) {
    if let Event::Status {
        status,
        reason,
        no_watcher,
    } = event
    {
        deliver_status(icon_id, status, reason, no_watcher, cx);
        return;
    }
    let state = cx.global::<TrayState>();
    let Some(shown) = state
        .shown
        .as_ref()
        .filter(|shown| shown.revision == revision)
    else {
        return;
    };
    let owner = shown.owner.clone();
    match event {
        Event::Activate => {
            let handler = state
                .handlers
                .get(&owner)
                .and_then(|handlers| handlers.activate.clone());
            let _group = tracing::info_span!("tray-activate", extension = owner.as_str()).entered();
            if let Some(handler) = handler {
                handler(cx);
                tracing::debug!("handled");
            } else {
                tracing::debug!("no handler");
            }
        }
        Event::Menu(path, preferred_window) => {
            let Some(action) = shown.actions.get(&path).map(|action| action.boxed_clone()) else {
                return;
            };
            let _group = tracing::info_span!(
                "tray-menu-action",
                extension = owner.as_str(),
                action = action.name()
            )
            .entered();
            let windows = cx.windows();
            let (window, target) = if let Some(window) = preferred_window
                .filter(|window| windows.contains(window))
                .or_else(|| cx.active_window().filter(|window| windows.contains(window)))
            {
                (Some(window), "window")
            } else if let Some(&window) = state
                .activation_history
                .iter()
                .rev()
                .find(|window| windows.contains(window))
            {
                (Some(window), "last active window")
            } else {
                (windows.first().copied(), "first window")
            };
            if let Some(window) = window
                && window
                    .update(cx, |_, window, cx| {
                        window.dispatch_action(action.boxed_clone(), cx)
                    })
                    .is_ok()
            {
                tracing::debug!(target, "dispatched");
                return;
            }
            crate::dispatch_action(cx, action.as_ref());
            tracing::debug!(target = "application", "dispatched");
        }
        Event::Status { .. } => unreachable!("handled before revision lookup"),
        #[cfg(windows)]
        Event::OpenMenu { .. } => unreachable!("handled before dispatch"),
    }
}
