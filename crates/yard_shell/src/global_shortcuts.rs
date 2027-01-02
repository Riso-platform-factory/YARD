//! System-wide shortcut registration from the extension handle.

mod backend;
mod chord;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod global_shortcuts_adapters;
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) mod global_shortcuts_adapters;
mod logging;
mod system;
#[cfg(test)]
mod tests;

pub use backend::GlobalShortcutBackend;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use backend::PendingGlobalShortcutRegister;
#[cfg(any(test, feature = "test-support"))]
pub use backend::{
    GlobalShortcutNativeDetails, GlobalShortcutNativeEvent, GlobalShortcutOp,
    PendingGlobalShortcutUnregister,
};
pub use chord::{GlobalShortcutChord, GlobalShortcutChordError};

use backend::{ConnectedBackend, NativeRegistration};
use futures::{StreamExt as _, channel::oneshot};
use gpui::{App, BackgroundExecutor, Global, Task};
use logging::{Cause, Diagnostics, register_span};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    future::Future,
    mem,
    pin::Pin,
    rc::{Rc, Weak},
    sync::Arc,
    task::{Context, Poll, ready},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalShortcutError {
    InvalidChord,
    DuplicateId,
    AlreadyRegistered,
    Conflict,
    Unavailable(GlobalShortcutUnavailable),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalShortcutUnavailable {
    Declined,
    NoBackend,
    ShuttingDown,
    Wayland,
    UnknownSession,
    NoService,
    UnsupportedPlatform,
}

impl GlobalShortcutError {
    fn reason(self) -> &'static str {
        match self {
            Self::InvalidChord => "invalid-chord",
            Self::DuplicateId => "duplicate-id",
            Self::AlreadyRegistered => "already-registered",
            Self::Conflict => "conflict",
            Self::Unavailable(reason) => match reason {
                GlobalShortcutUnavailable::Declined => "declined",
                GlobalShortcutUnavailable::NoBackend => "no-backend",
                GlobalShortcutUnavailable::ShuttingDown => "shutting-down",
                GlobalShortcutUnavailable::Wayland => "wayland",
                GlobalShortcutUnavailable::UnknownSession => "unknown-session",
                GlobalShortcutUnavailable::NoService => "no-service",
                GlobalShortcutUnavailable::UnsupportedPlatform => "unsupported-platform",
            },
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for GlobalShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "global shortcut: {}", self.reason())
    }
}

impl std::error::Error for GlobalShortcutError {}

const SHUTTING_DOWN: GlobalShortcutError =
    GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown);

#[derive(Default)]
struct Service {
    installed: Option<Rc<Installed>>,
    delivery: Option<Task<()>>,
    quitting: Rc<Cell<bool>>,
}

impl Global for Service {}

struct Installed {
    backend: ConnectedBackend,
    diagnostics: Arc<Diagnostics>,
    entries: RefCell<BTreeMap<u64, Entry>>,
    quitting: Rc<Cell<bool>>,
    executor: BackgroundExecutor,
}

type Callback = Box<dyn FnMut(&mut App)>;

struct Entry {
    extension: String,
    id: String,
    native: Arc<NativeRegistration>,
    callback: Option<Rc<RefCell<Callback>>>,
}

/// Returns the installed global shortcuts backend, if any.
pub fn global_shortcuts_backend(cx: &App) -> Option<&GlobalShortcutBackend> {
    Some(
        &cx.try_global::<Service>()?
            .installed
            .as_ref()?
            .backend
            .handle,
    )
}

/// Installs and connects the global shortcuts backend if none is active.
pub fn set_global_shortcuts_backend(cx: &mut App, backend: GlobalShortcutBackend) {
    let service = service(cx);
    if service.installed.is_some() || service.quitting.get() {
        return;
    }
    let quitting = service.quitting.clone();
    let Ok((backend, mut receiver)) = backend.connect(cx) else {
        return;
    };
    let installed = Rc::new(Installed {
        backend,
        diagnostics: Arc::default(),
        entries: RefCell::default(),
        quitting,
        executor: cx.background_executor().clone(),
    });
    let target = Rc::downgrade(&installed);
    let delivery = cx.spawn(async move |cx| {
        while let Some(id) = receiver.next().await {
            let Some(installed) = target.upgrade() else {
                return;
            };
            cx.update(|cx| installed.deliver(id, cx));
        }
        if let Some(installed) = target.upgrade() {
            let entries = mem::take(&mut *installed.entries.borrow_mut());
            drop(entries);
        }
    });
    let service = cx.global_mut::<Service>();
    service.installed = Some(installed);
    service.delivery = Some(delivery);
}

fn service(cx: &mut App) -> &Service {
    if !cx.has_global::<Service>() {
        cx.set_global(Service::default());
        cx.on_app_quit(|cx| {
            let service = cx.global_mut::<Service>();
            service.quitting.set(true);
            service.delivery.take();
            let shutdown = service
                .installed
                .clone()
                .and_then(|installed| installed.quit());
            let executor = cx.background_executor().clone();
            async move {
                if let Some(shutdown) = shutdown {
                    shutdown.wait(executor).await;
                }
            }
        })
        .detach();
    }
    cx.global::<Service>()
}

impl Installed {
    fn deliver(&self, id: u64, cx: &mut App) {
        if self.quitting.get() || self.backend.unavailable().is_some() {
            return;
        }
        let Some((extension, callback)) = self.entries.borrow().get(&id).and_then(|entry| {
            entry
                .native
                .holds_slot()
                .then(|| (entry.extension.clone(), entry.callback.clone()))
                .and_then(|(extension, callback)| Some((extension, callback?)))
        }) else {
            return;
        };
        tracing::trace!(
            extension,
            backend = self.backend.code(),
            "global shortcut pressed"
        );
        callback.borrow_mut()(cx);
    }

    fn release(&self, id: u64, cause: Cause) -> Option<oneshot::Receiver<backend::NativeResult>> {
        let entry = self.entries.borrow_mut().remove(&id)?;
        self.backend.release(&entry.native, cause)
    }

    fn quit(&self) -> Option<system::Shutdown> {
        let entries = mem::take(&mut *self.entries.borrow_mut());
        for entry in entries.into_values() {
            self.backend.release(&entry.native, Cause::Quit);
        }
        self.backend.stop(Cause::Quit)
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        if self.quitting.get() {
            return;
        }
        for entry in self.entries.get_mut().values() {
            self.backend.release(&entry.native, Cause::Drop);
        }
        self.backend.stop(Cause::Drop);
    }
}

/// Owns a confirmed system-wide shortcut until it is dropped, closed, or the app quits.
#[must_use]
pub struct GlobalShortcutRegistration {
    installed: Weak<Installed>,
    id: Option<u64>,
}

impl fmt::Debug for GlobalShortcutRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GlobalShortcutRegistration { .. }")
    }
}

impl GlobalShortcutRegistration {
    pub fn assigned_trigger(&self) -> Option<gpui::SharedString> {
        let installed = self.installed.upgrade()?;
        let entries = installed.entries.borrow();
        entries
            .get(&self.id?)?
            .native
            .assigned_trigger
            .lock()
            .unwrap()
            .clone()
    }

    /// Retires the callback and releases the shortcut, reporting a native release failure.
    pub fn close(mut self) -> Task<Result<(), GlobalShortcutError>> {
        let Some((executor, response)) = self.release(Cause::Close) else {
            return Task::ready(Ok(()));
        };
        executor.spawn(async move { response.await.unwrap_or(Err(GlobalShortcutError::Failed)) })
    }

    fn release(
        &mut self,
        cause: Cause,
    ) -> Option<(BackgroundExecutor, oneshot::Receiver<backend::NativeResult>)> {
        let id = self.id.take()?;
        let installed = self.installed.upgrade()?;
        let response = installed.release(id, cause)?;
        Some((installed.executor.clone(), response))
    }
}

impl Drop for GlobalShortcutRegistration {
    fn drop(&mut self) {
        // Async release logs any unregister failure; callers await close().
        drop(self.release(Cause::Drop));
    }
}

/// A registration in progress. Dropping it cancels the request and releases any native grant.
#[must_use = "await the request to keep the shortcut registered"]
pub struct GlobalShortcutRequest {
    quitting: Rc<Cell<bool>>,
    result: Result<PendingRequest, GlobalShortcutError>,
}

struct PendingRequest {
    registration: Option<GlobalShortcutRegistration>,
    response: oneshot::Receiver<Result<(), GlobalShortcutError>>,
    callback: Option<Callback>,
}

impl Future for GlobalShortcutRequest {
    type Output = Result<GlobalShortcutRegistration, GlobalShortcutError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // Quit can win after either a native confirmation or an immediate refusal.
        if this.quitting.get() {
            this.result = Err(SHUTTING_DOWN);
        }
        let request = match &mut this.result {
            Ok(request) => request,
            Err(error) => return Poll::Ready(Err(*error)),
        };
        let registration = request
            .registration
            .as_ref()
            .expect("request already resolved");
        let Some(installed) = registration.installed.upgrade() else {
            request.registration.take();
            return Poll::Ready(Err(SHUTTING_DOWN));
        };
        if let Some(error) = installed.backend.unavailable() {
            request.registration.take();
            return Poll::Ready(Err(error));
        }
        let result = ready!(Pin::new(&mut request.response).poll(cx)).unwrap_or(Err(SHUTTING_DOWN));
        let registration = request.registration.take().unwrap();
        result?;
        let callback = request.callback.take().unwrap();
        let mut entries = installed.entries.borrow_mut();
        let Some(entry) = entries.get_mut(&registration.id.unwrap()) else {
            return Poll::Ready(Err(installed
                .backend
                .unavailable()
                .unwrap_or(SHUTTING_DOWN)));
        };
        entry.callback = Some(Rc::new(RefCell::new(callback)));
        Poll::Ready(Ok(registration))
    }
}

impl crate::Extension {
    /// Starts registering a shortcut and returns a future that waits for confirmation.
    /// The callback runs on the application's UI thread while the registration is held.
    pub fn register_global_shortcut(
        &self,
        cx: &mut App,
        id: &str,
        chord: &str,
        callback: impl FnMut(&mut App) + 'static,
    ) -> GlobalShortcutRequest {
        let description = yard_i18n::try_t(cx, &format!("{}.global_shortcut.{}", self.name, id))
            .map_or_else(|| id.to_owned(), |s| s.to_string());
        let service = service(cx);
        let installed = service.installed.as_ref();
        let backend = installed.map_or("none", |installed| installed.backend.code());
        let span = register_span(&self.name, backend);
        let result = span.in_scope(|| {
            if service.quitting.get() {
                return Err(SHUTTING_DOWN);
            }
            let installed = installed.ok_or(GlobalShortcutError::Unavailable(
                GlobalShortcutUnavailable::NoBackend,
            ))?;
            let chord =
                GlobalShortcutChord::parse(chord).map_err(|_| GlobalShortcutError::InvalidChord)?;
            installed.backend.validate(&chord)?;
            if let Some(error) = installed.backend.unavailable() {
                return Err(error);
            }
            let entries = installed.entries.borrow();
            let mut reserved = entries.values().filter(|entry| entry.native.holds_slot());
            if reserved
                .clone()
                .any(|entry| entry.extension == self.name && entry.id == id)
            {
                return Err(GlobalShortcutError::DuplicateId);
            }
            if reserved.any(|entry| entry.native.chord == chord) {
                return Err(GlobalShortcutError::AlreadyRegistered);
            }
            drop(entries);

            let (native, response) = installed.backend.register(
                chord,
                &self.name,
                id,
                description,
                &span,
                installed.diagnostics.clone(),
            )?;
            let native_id = native.id;
            installed.entries.borrow_mut().insert(
                native_id,
                Entry {
                    extension: self.name.clone(),
                    id: id.to_owned(),
                    native,
                    callback: None,
                },
            );
            Ok(PendingRequest {
                registration: Some(GlobalShortcutRegistration {
                    installed: Rc::downgrade(installed),
                    id: Some(native_id),
                }),
                response,
                callback: Some(Box::new(callback)),
            })
        });
        if let Err(error) = result {
            span.in_scope(|| match installed {
                Some(installed) => installed.diagnostics.registered(Err(error)),
                None => Diagnostics::default().registered(Err(error)),
            });
        }
        GlobalShortcutRequest {
            quitting: service.quitting.clone(),
            result,
        }
    }
}
