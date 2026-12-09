use super::super::super::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable,
    dock_taskbar_adapters::linux::{
        X11_ATOM_NET_SUPPORTED, X11Atom, X11AttentionApi, X11ClientMessage, X11Window,
        x11_attention,
    },
};
use DockTaskbarFailure::Attention;
use DockTaskbarResult::{Failed, Submitted, Unavailable};
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::{
    protocol::{
        ErrorKind,
        xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
    },
    xcb_ffi::XCBConnection,
};

pub(super) fn attention(window: &Window, on: bool) -> DockTaskbarResult {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return Unavailable(DockTaskbarUnavailable::NoSurface);
    };
    let RawWindowHandle::Xcb(handle) = handle.as_raw() else {
        return Unavailable(DockTaskbarUnavailable::NoSurface);
    };
    let Ok(display) = window.display_handle() else {
        return Unavailable(DockTaskbarUnavailable::NoSurface);
    };
    let RawDisplayHandle::Xcb(display) = display.as_raw() else {
        return Unavailable(DockTaskbarUnavailable::NoSurface);
    };
    let Some(connection) = display.connection else {
        return Unavailable(DockTaskbarUnavailable::NoSurface);
    };
    // SAFETY: The wrapper borrows GPUI's XCB connection within the
    // display-handle lifetime. GPUI remains responsible for its event queue.
    let Ok(connection) =
        (unsafe { XCBConnection::from_raw_xcb_connection(connection.as_ptr(), false) })
    else {
        return Failed(Attention);
    };
    let window = handle.window.get();
    let Ok(geometry) = connection.get_geometry(window) else {
        return Failed(Attention);
    };
    let root = match geometry.reply() {
        Ok(reply) => reply.root,
        Err(x11rb::errors::ReplyError::X11Error(err))
            if matches!(err.error_kind, ErrorKind::Drawable | ErrorKind::Window) =>
        {
            return if on {
                Unavailable(DockTaskbarUnavailable::NoSurface)
            } else {
                Submitted
            };
        }
        Err(_) => return Failed(Attention),
    };
    x11_attention(&mut NativeX11 { connection, root }, window, on)
}

struct NativeX11 {
    connection: XCBConnection,
    root: X11Window,
}

impl X11AttentionApi for NativeX11 {
    fn intern_atom(&mut self, name: &str) -> Result<X11Atom, DockTaskbarFailure> {
        atom(&self.connection, name)
    }

    fn net_supported(&self) -> Result<Vec<X11Atom>, DockTaskbarFailure> {
        let property = atom(&self.connection, X11_ATOM_NET_SUPPORTED)?;
        let reply = self
            .connection
            .get_property(false, self.root, property, AtomEnum::ATOM, 0, u32::MAX)
            .map_err(|_| Attention)?
            .reply()
            .map_err(|_| Attention)?;
        Ok(reply.value32().into_iter().flatten().collect())
    }

    fn is_window_alive(&self, window: X11Window) -> bool {
        self.connection
            .get_geometry(window)
            .is_ok_and(|reply| reply.reply().is_ok())
    }

    fn send_root_client_message(
        &mut self,
        message: X11ClientMessage,
    ) -> Result<(), DockTaskbarFailure> {
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ClientMessageEvent::new(32, message.window, message.message_type, message.data),
            )
            .map_err(|_| Attention)?
            .check()
            .map_err(|_| Attention)
    }
}

fn atom(connection: &XCBConnection, name: &str) -> Result<X11Atom, DockTaskbarFailure> {
    Ok(connection
        .intern_atom(false, name.as_bytes())
        .map_err(|_| Attention)?
        .reply()
        .map_err(|_| Attention)?
        .atom)
}
