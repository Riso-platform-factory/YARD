mod wayland;

use std::{
    fs::File,
    future::Future,
    pin::pin,
    sync::{Arc, OnceLock},
};

use ashpd::{
    Error, WindowIdentifier, WindowIdentifierType,
    desktop::{
        ResponseError,
        print::{OutputFileFormat, PreparePrintOptions, PrintOptions, PrintProxy},
    },
    zbus::{self, Connection, connection::Builder, fdo},
};
use futures::{
    FutureExt as _,
    future::{BoxFuture, Either, select},
};
use gpui::{AnyWindowHandle, AsyncApp, BackgroundExecutor, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use tracing::{instrument::WithSubscriber as _, subscriber::NoSubscriber};

use super::{ExportedParent, PortalError, PortalResponse, PortalTransport, PrintOutcome};

const TITLE: &str = "Document";
const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PRINT_INTERFACE: &str = "org.freedesktop.portal.Print";
const PRINT_PATH: &str = "/org/freedesktop/portal/desktop";

struct Transport {
    connection: Connection,
    proxy: Arc<OnceLock<Arc<PrintProxy>>>,
    executor: BackgroundExecutor,
}

pub(super) async fn connect(cx: &AsyncApp) -> Result<Arc<dyn PortalTransport>, PrintOutcome> {
    async {
        let builder = Builder::session().map_err(|_| PrintOutcome::Unavailable)?;
        let connection = builder
            .internal_executor(false)
            .build()
            .await
            .map_err(|error| match &error {
                zbus::Error::Address(_) => PrintOutcome::Unavailable,
                zbus::Error::InputOutput(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    PrintOutcome::Unavailable
                }
                _ => PrintOutcome::Failed,
            })?;
        Ok(Arc::new(Transport {
            connection,
            proxy: Arc::default(),
            executor: cx.background_executor().clone(),
        }) as Arc<dyn PortalTransport>)
    }
    .with_subscriber(NoSubscriber::default())
    .await
}

impl Drop for Transport {
    fn drop(&mut self) {
        let connection = self.connection.clone();
        tracing::subscriber::with_default(NoSubscriber::default(), || {
            drop(std::mem::take(&mut self.proxy));
            self.executor
                .spawn(
                    async move {
                        // Proxy cleanup can leave queued tasks holding the
                        // connection. Shut down the socket so the portal ends
                        // any interaction belonging to this peer.
                        // Fails only if the connection is already closed during Drop cleanup.
                        drive(&connection, connection.clone().close()).await.ok();
                        let executor = connection.executor().clone();
                        drop(connection);
                        while !executor.is_empty() {
                            executor.tick().await;
                        }
                    }
                    .with_subscriber(NoSubscriber::default()),
                )
                .detach();
        });
    }
}

impl PortalTransport for Transport {
    fn has_print_service(&self) -> BoxFuture<'static, Result<bool, PortalError>> {
        let connection = self.connection.clone();
        let slot = self.proxy.clone();
        async move {
            let probe = async {
                let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(&connection)
                    .destination(DESTINATION)?
                    .path(PRINT_PATH)?
                    .interface(PRINT_INTERFACE)?
                    .cache_properties(zbus::proxy::CacheProperties::No)
                    .build()
                    .await?;
                proxy.get_property::<u32>("version").await
            };
            drive(&connection, async {
                match probe.await {
                    Ok(1..) => {
                        let proxy = PrintProxy::with_connection(connection.clone())
                            .await
                            .map_err(transport_error)?;
                        // OnceLock::set fails only when the proxy is already initialized.
                        slot.set(Arc::new(proxy)).ok();
                        Ok(true)
                    }
                    Ok(0) => Ok(false),
                    Err(error) => print_capability_error(error),
                }
            })
            .await
        }
        .with_subscriber(NoSubscriber::default())
        .boxed()
    }

    fn prepare_print(
        &self,
        parent: Option<String>,
    ) -> BoxFuture<'static, Result<PortalResponse<u32>, PortalError>> {
        let connection = self.connection.clone();
        let proxy = self.proxy.get().cloned();
        async move {
            let proxy = proxy.ok_or_else(|| PortalError(String::new()))?;
            let parent = parse_parent(parent)?;
            drive(&connection, async {
                let result = proxy
                    .prepare_print(
                        parent.as_ref(),
                        TITLE,
                        Default::default(),
                        Default::default(),
                        PreparePrintOptions::default()
                            .set_modal(true)
                            .set_supported_output_file_formats([OutputFileFormat::Pdf]),
                    )
                    .await
                    .and_then(|request| request.response())
                    .map(|prepared| prepared.token);
                response(result)
            })
            .await
        }
        .with_subscriber(NoSubscriber::default())
        .boxed()
    }

    fn print(
        &self,
        parent: Option<String>,
        token: u32,
        pdf: File,
    ) -> BoxFuture<'static, Result<PortalResponse<()>, PortalError>> {
        let connection = self.connection.clone();
        let proxy = self.proxy.get().cloned();
        async move {
            let proxy = proxy.ok_or_else(|| PortalError(String::new()))?;
            let parent = parse_parent(parent)?;
            drive(&connection, async {
                let result = proxy
                    .print(
                        parent.as_ref(),
                        TITLE,
                        &pdf,
                        PrintOptions::default()
                            .set_token(token)
                            .set_modal(true)
                            .set_supported_output_file_formats([OutputFileFormat::Pdf]),
                    )
                    .await
                    .and_then(|request| request.response());
                response(result)
            })
            .await
        }
        .with_subscriber(NoSubscriber::default())
        .boxed()
    }
}

fn parse_parent(parent: Option<String>) -> Result<Option<WindowIdentifier>, PortalError> {
    parent
        .map(|parent| parent.parse::<WindowIdentifierType>().map(Into::into))
        .transpose()
        .map_err(transport_error)
}

fn print_capability_error(error: zbus::Error) -> Result<bool, PortalError> {
    match fdo::Error::from(error) {
        fdo::Error::ServiceUnknown(_)
        | fdo::Error::NameHasNoOwner(_)
        | fdo::Error::UnknownObject(_)
        | fdo::Error::UnknownInterface(_)
        | fdo::Error::UnknownMethod(_)
        | fdo::Error::UnknownProperty(_) => Ok(false),
        fdo::Error::InvalidArgs(details) if details.contains(PRINT_INTERFACE) => Ok(false),
        error => Err(transport_error(error)),
    }
}

fn response<T>(response: Result<T, Error>) -> Result<PortalResponse<T>, PortalError> {
    match response {
        Ok(value) => Ok(PortalResponse::Success(value)),
        Err(Error::Response(ResponseError::Cancelled)) => Ok(PortalResponse::Cancelled),
        Err(Error::NoResponse | Error::Response(ResponseError::Other)) => Ok(PortalResponse::Other),
        Err(error) => Err(transport_error(error)),
    }
}

fn transport_error(error: impl std::fmt::Display) -> PortalError {
    PortalError(error.to_string())
}

async fn drive<T>(connection: &Connection, operation: impl Future<Output = T>) -> T {
    // Poll together so the result is recorded in the same foreground turn
    // that decodes the portal's response.
    let driver = async {
        loop {
            connection.executor().tick().await;
        }
    };
    match select(pin!(operation), pin!(driver)).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => unreachable!("the D-Bus executor driver runs until dropped"),
    }
}

pub(super) fn has_native_parent(window: AnyWindowHandle, cx: &AsyncApp) -> bool {
    cx.update(|cx| {
        window
            .update(cx, |_, window, _| {
                matches!(
                    HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
                    Ok(RawWindowHandle::Xcb(_)
                        | RawWindowHandle::Xlib(_)
                        | RawWindowHandle::Wayland(_))
                )
            })
            .unwrap_or(false)
    })
}

enum Parent {
    X11(WindowIdentifier),
    Wayland(Box<wayland::Export>),
}

pub(super) async fn export_parent(
    window: AnyWindowHandle,
    cx: &AsyncApp,
) -> Result<Option<ExportedParent>, PrintOutcome> {
    let parent = cx
        .update(|cx| window.update(cx, |_, window, _| parent_handle(window)))
        .ok()
        .flatten();
    match parent {
        Some(Parent::X11(identifier)) => Ok(Some(ExportedParent {
            identifier: identifier.to_string(),
            keep_alive: Box::new(()),
        })),
        Some(Parent::Wayland(mut export)) => {
            let Some(identifier) = export.handle(cx).await? else {
                return Ok(None);
            };
            Ok(Some(ExportedParent {
                identifier: WindowIdentifier::from_xdg_foreign_exported(identifier).to_string(),
                keep_alive: export,
            }))
        }
        None => Ok(None),
    }
}

fn parent_handle(window: &Window) -> Option<Parent> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(Parent::X11(WindowIdentifier::from_xid(
            handle.window.get().into(),
        ))),
        RawWindowHandle::Xlib(handle) if handle.window != 0 => {
            Some(Parent::X11(WindowIdentifier::from_xid(handle.window)))
        }
        RawWindowHandle::Wayland(surface) => {
            let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
                return None;
            };
            // SAFETY: GPUI lends both handles on its foreground thread. The print
            // request drops this export in the close/quit observer before GPUI can
            // replace or tear down the backing display.
            unsafe { wayland::Export::new(surface.surface, display.display) }
                .map(Box::new)
                .map(Parent::Wayland)
        }
        _ => None,
    }
}
