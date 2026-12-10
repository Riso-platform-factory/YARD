//! System-wide shortcut registration from the extension handle.

mod backend;
mod chord;
mod logging;
#[cfg(test)]
mod tests;

pub use backend::{
    GlobalShortcutBackend, GlobalShortcutNativeDetails, GlobalShortcutNativeEvent,
    GlobalShortcutOp, PendingGlobalShortcutRegister,
};
pub use chord::{GlobalShortcutChord, GlobalShortcutChordError};

use backend::NativeRegistration;
use futures::{StreamExt as _, channel::oneshot};
use gpui::{App, Global, Task};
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
    backend: GlobalShortcutBackend,
    diagnostics: Arc<Diagnostics>,
    entries: RefCell<BTreeMap<u64, Entry>>,
    quitting: Rc<Cell<bool>>,
}

type Callback = Box<dyn FnMut(&mut App)>;

struct Entry {
    extension: String,
    id: String,
    native: Arc<NativeRegistration>,
    callback: Option<Rc<RefCell<Callback>>>,
}

#[doc(hidden)]
pub fn global_shortcuts_backend(cx: &App) -> Option<&GlobalShortcutBackend> {
    Some(&cx.try_global::<Service>()?.installed.as_ref()?.backend)
}

#[doc(hidden)]
pub fn set_global_shortcuts_backend(cx: &mut App, backend: GlobalShortcutBackend) {
    let service = service(cx);
    if service.installed.is_some() || service.quitting.get() {
        return;
    }
    let Ok(receiver) = backend.connect() else {
        return;
    };
    let installed = Rc::new(Installed {
        backend,
        diagnostics: Arc::default(),
        entries: RefCell::default(),
        quitting: service.quitting.clone(),
    });
    let target = Rc::downgrade(&installed);
    let delivery = receiver.map(|mut receiver| {
        cx.spawn(async move |cx| {
            while let Some(id) = receiver.next().await {
                let Some(installed) = target.upgrade() else {
                    break;
                };
                cx.update(|cx| installed.deliver(id, cx));
            }
        })
    });
    let service = cx.global_mut::<Service>();
    service.installed = Some(installed);
    service.delivery = delivery;
}

fn service(cx: &mut App) -> &Service {
    if !cx.has_global::<Service>() {
        cx.set_global(Service::default());
        cx.on_app_quit(|cx| {
            let service = cx.global_mut::<Service>();
            service.quitting.set(true);
            service.delivery.take();
            if let Some(installed) = service.installed.clone() {
                installed.quit();
            }
            async {}
        })
        .detach();
    }
    cx.global::<Service>()
}

impl Installed {
    fn deliver(&self, id: u64, cx: &mut App) {
        if self.quitting.get() {
            return;
        }
        let Some((extension, callback)) = self
            .entries
            .borrow()
            .get(&id)
            .and_then(|entry| Some((entry.extension.clone(), entry.callback.clone()?)))
        else {
            return;
        };
        tracing::trace!(
            extension,
            backend = self.backend.code(),
            "global shortcut pressed"
        );
        callback.borrow_mut()(cx);
    }

    fn release(&self, id: u64, cause: Cause) -> Result<(), GlobalShortcutError> {
        let entry = self.entries.borrow_mut().remove(&id);
        match entry {
            Some(entry) => entry.native.release(cause),
            None => Ok(()),
        }
    }

    fn quit(&self) {
        let entries = mem::take(&mut *self.entries.borrow_mut());
        for entry in entries.into_values() {
            let _ = entry.native.release(Cause::Quit);
        }
        self.backend.retry_failed_releases(Cause::Quit);
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        for entry in self.entries.get_mut().values() {
            let _ = entry.native.release(Cause::Drop);
        }
        self.backend.retry_failed_releases(Cause::Drop);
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
    /// Retires the callback and releases the shortcut, reporting a native release failure.
    pub fn close(mut self) -> Task<Result<(), GlobalShortcutError>> {
        Task::ready(self.release(Cause::Close))
    }

    fn release(&mut self, cause: Cause) -> Result<(), GlobalShortcutError> {
        match (self.id.take(), self.installed.upgrade()) {
            (Some(id), Some(installed)) => installed.release(id, cause),
            _ => Ok(()),
        }
    }
}

impl Drop for GlobalShortcutRegistration {
    fn drop(&mut self) {
        let _ = self.release(Cause::Drop);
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
        let result = ready!(Pin::new(&mut request.response).poll(cx)).unwrap_or(Err(SHUTTING_DOWN));
        let registration = request.registration.take().unwrap();
        result?;
        let callback = request.callback.take().unwrap();
        installed
            .entries
            .borrow_mut()
            .get_mut(&registration.id.unwrap())
            .unwrap()
            .callback = Some(Rc::new(RefCell::new(callback)));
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
