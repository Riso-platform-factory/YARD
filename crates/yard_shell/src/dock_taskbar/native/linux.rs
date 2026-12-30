use super::super::{
    Diagnostics, DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, Write,
    attention::Scope,
    dock_taskbar_adapters::linux::{
        AsyncLinuxDockAdapter, LAUNCHER_ENTRY_BUS_NAME, LAUNCHER_ENTRY_INTERFACE,
        LAUNCHER_ENTRY_SIGNAL, LauncherEntryMessage, LauncherEntryValue, LinuxLauncherTransport,
        desktop_entry_filename, launcher_urgent_field,
    },
};
use DockTaskbarFailure::{Clear, Connection};
use DockTaskbarResult::{Failed, Submitted, Unavailable};
use DockTaskbarUnavailable::{NoLauncher, ShuttingDown};
use futures::{FutureExt as _, StreamExt as _, future::Either, lock::Mutex};
use gpui::{AnyWindowHandle, App, AsyncApp, BackgroundExecutor, Task, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};
use zbus::{
    Connection as Bus,
    fdo::{DBusProxy, NameOwnerChangedStream},
    names::BusName,
    zvariant::Value,
};

type Adapter = AsyncLinuxDockAdapter<Transport>;

#[path = "linux_x11.rs"]
mod x11;

#[derive(Clone)]
pub(in crate::dock_taskbar) struct System(Rc<State>);

struct State {
    desktop_id: String,
    adapter: Mutex<Option<Rc<Adapter>>>,
    stopping: Cell<bool>,
    urgent_allowed: Rc<Cell<bool>>,
    watch: RefCell<Option<Task<()>>>,
    executor: BackgroundExecutor,
    diagnostics: Arc<Diagnostics>,
}

impl System {
    pub(in crate::dock_taskbar) const NAME: &str = "linux";

    pub(in crate::dock_taskbar) fn new(
        identifier: &str,
        cx: &mut App,
        diagnostics: Arc<Diagnostics>,
    ) -> Self {
        Self(Rc::new(State {
            desktop_id: identifier.to_owned(),
            adapter: Mutex::new(None),
            stopping: Cell::new(false),
            urgent_allowed: Rc::default(),
            watch: RefCell::new(None),
            executor: cx.background_executor().clone(),
            diagnostics,
        }))
    }

    pub(in crate::dock_taskbar) async fn write(
        &self,
        write: Write,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        if self.0.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        // Refuse unsupported progress without connecting to the desktop.
        if let Write::Progress(progress) = write
            && !matches!(
                progress,
                super::super::TaskbarProgress::None | super::super::TaskbarProgress::Normal(_)
            )
        {
            return Unavailable(DockTaskbarUnavailable::UnsupportedMode);
        }
        let adapter = match self.adapter(cx).await {
            Ok(adapter) => adapter,
            Err(result) => return result,
        };
        adapter.write(write).await
    }

    pub(in crate::dock_taskbar) fn attention_scope(
        &self,
        window: &Window,
    ) -> Result<Scope, DockTaskbarUnavailable> {
        match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Xcb(_)) => Ok(Scope::Window),
            Ok(RawWindowHandle::Wayland(_)) => Ok(Scope::Application),
            _ => Err(DockTaskbarUnavailable::NoSurface),
        }
    }

    pub(in crate::dock_taskbar) async fn attention(
        &self,
        window: AnyWindowHandle,
        scope: Scope,
        on: bool,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        if self.0.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        if scope == Scope::Window {
            return window
                .update(cx, |_, window, _| x11::attention(window, on))
                .unwrap_or(if on {
                    Unavailable(DockTaskbarUnavailable::NoSurface)
                } else {
                    Submitted
                });
        }
        if on {
            self.0.urgent_allowed.set(true);
            match self.adapter(cx).await {
                Ok(adapter) => adapter.request_urgency().await,
                Err(result) => result,
            }
        } else {
            let adapter = self.0.adapter.lock().await.clone();
            match adapter {
                Some(adapter) => adapter.clear_urgency().await,
                None => Submitted,
            }
        }
    }

    pub(in crate::dock_taskbar) fn end_urgency(&self) {
        self.0.urgent_allowed.set(false);
    }

    pub(in crate::dock_taskbar) fn clear_x11_attention(
        &self,
        window: AnyWindowHandle,
        cx: &mut App,
    ) -> DockTaskbarResult {
        window
            .update(cx, |_, window, _| x11::attention(window, false))
            .unwrap_or(Submitted)
    }

    async fn adapter(&self, cx: &mut AsyncApp) -> Result<Rc<Adapter>, DockTaskbarResult> {
        let mut slot = self.0.adapter.lock().await;
        if let Some(adapter) = slot.as_ref() {
            return Ok(adapter.clone());
        }
        let builder = zbus::connection::Builder::session().map_err(|_| Unavailable(NoLauncher))?;
        let bus = builder
            .method_timeout(Duration::from_millis(100))
            .build()
            .await
            .map_err(|_| Unavailable(NoLauncher))?;
        let changes = DBusProxy::new(&bus)
            .await
            .map_err(|_| Failed(Connection))?
            .receive_name_owner_changed_with_args(&[(0, LAUNCHER_ENTRY_BUS_NAME)])
            .await
            .map_err(|_| Failed(Connection))?;
        let adapter = Rc::new(Adapter::with_urgency(
            self.0.desktop_id.clone(),
            Transport(Some(bus)),
            self.0.urgent_allowed.clone(),
        ));
        *slot = Some(adapter.clone());
        if self.0.stopping.get() {
            adapter.start_quit();
            return Err(Unavailable(ShuttingDown));
        }
        let weak = Rc::downgrade(&adapter);
        let diagnostics = self.0.diagnostics.clone();
        let executor = self.0.executor.clone();
        self.0.watch.replace(Some(cx.spawn(async move |_| {
            watch_launcher(changes, weak, diagnostics, executor).await
        })));
        Ok(adapter)
    }

    pub(in crate::dock_taskbar) fn start_quit(&self) {
        self.0.stopping.set(true);
        self.end_urgency();
        if let Some(slot) = self.0.adapter.try_lock()
            && let Some(adapter) = slot.as_ref()
        {
            adapter.start_quit();
        }
    }

    pub(in crate::dock_taskbar) async fn quit(&self) -> DockTaskbarResult {
        let quit = async {
            let adapter = self.0.adapter.lock().await.take();
            match adapter {
                Some(adapter) => adapter.quit_clear_and_close().await,
                None => Submitted,
            }
        };
        let timer = self.0.executor.timer(Duration::from_millis(150));
        let result = match futures::future::select(quit.boxed_local(), timer).await {
            Either::Left((result, _)) => result,
            // Dropping the watcher and the service worker discards this connection.
            // No clear may follow a frame that did not finish before the deadline.
            Either::Right(_) => {
                if let Some(mut slot) = self.0.adapter.try_lock() {
                    slot.take();
                }
                Failed(Clear)
            }
        };
        self.0.watch.borrow_mut().take();
        result
    }
}

async fn watch_launcher(
    mut changes: NameOwnerChangedStream,
    adapter: Weak<Adapter>,
    diagnostics: Arc<Diagnostics>,
    executor: BackgroundExecutor,
) {
    loop {
        let event =
            futures::future::select(changes.next(), executor.timer(Duration::from_secs(1))).await;
        let cleanup = match event {
            Either::Left((Some(change), _)) => Some(change),
            Either::Left((None, _)) => break,
            Either::Right(_) => None,
        };
        let Some(adapter) = adapter.upgrade() else {
            break;
        };
        let result = if let Some(change) = cleanup {
            let Ok(args) = change.args() else { continue };
            if args.new_owner().is_some() {
                adapter.on_launcher_owner_changed().await
            } else if let Some(old_owner) = args.old_owner().as_ref() {
                adapter.on_launcher_owner_lost(old_owner.as_str()).await
            } else {
                continue;
            }
        } else {
            adapter.retry_urgency_cleanup().await
        };
        match result {
            Unavailable(ShuttingDown) => break,
            Failed(failure) => diagnostics.failure(failure),
            _ => (),
        }
    }
}

struct Transport(Option<Bus>);

impl LinuxLauncherTransport for Transport {
    fn desktop_file_installed(&self, desktop_id: &str) -> bool {
        desktop_file_installed(desktop_id)
    }

    async fn launcher_owner(&mut self) -> Result<Option<String>, DockTaskbarFailure> {
        let bus = self.0.as_ref().ok_or(Connection)?;
        let proxy = DBusProxy::new(bus).await.map_err(|_| Connection)?;
        let name = BusName::try_from(LAUNCHER_ENTRY_BUS_NAME).expect("valid launcher bus name");
        match proxy.get_name_owner(name).await {
            Ok(owner) => Ok(Some(owner.to_string())),
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => Ok(None),
            Err(_) => Err(Connection),
        }
    }

    async fn recipient_alive(&mut self, recipient: &str) -> Result<bool, DockTaskbarFailure> {
        let bus = self.0.as_ref().ok_or(Connection)?;
        let proxy = DBusProxy::new(bus).await.map_err(|_| Connection)?;
        let name = BusName::try_from(recipient).map_err(|_| Connection)?;
        proxy.name_has_owner(name).await.map_err(|_| Connection)
    }

    async fn emit_update(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
    ) -> Result<(), DockTaskbarFailure> {
        self.emit_update_with_urgent(owner, message, false).await
    }

    async fn emit_update_with_urgent(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
        urgent: bool,
    ) -> Result<(), DockTaskbarFailure> {
        let fields = message
            .properties
            .to_dbus_fields()
            .into_iter()
            .chain([launcher_urgent_field(urgent)])
            .map(|(key, value)| {
                let value = match value {
                    LauncherEntryValue::Int64(value) => Value::from(value),
                    LauncherEntryValue::Bool(value) => Value::from(value),
                    LauncherEntryValue::Float64(value) => Value::from(value),
                };
                (key, value)
            })
            .collect::<HashMap<_, _>>();
        self.0
            .as_ref()
            .ok_or(Connection)?
            .emit_signal(
                Some(owner),
                "/com/canonical/unity/launcherentry",
                LAUNCHER_ENTRY_INTERFACE,
                LAUNCHER_ENTRY_SIGNAL,
                &(message.app_uri.as_str(), fields),
            )
            .await
            .map_err(|_| Connection)
    }

    async fn close(&mut self) -> Result<(), DockTaskbarFailure> {
        if let Some(bus) = self.0.take() {
            bus.close().await.map_err(|_| Connection)?;
        }
        Ok(())
    }
}

fn desktop_file_installed(desktop_id: &str) -> bool {
    if desktop_id.is_empty() || desktop_id.contains('/') {
        return false;
    }
    let filename = desktop_entry_filename(desktop_id);
    let home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    // TODO(foreground-blocking): The launcher checks for an installed desktop entry. Moved off the UI thread by #223.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): desktop entry lookup"
    )]
    home.into_iter()
        .chain(env::split_paths(&dirs))
        .filter(|path| path.is_absolute())
        .any(|path| path.join("applications").join(&filename).is_file())
}
