use super::{
    AlwaysOnTopResult, always_on_top_ewmh_message, always_on_top_ewmh_supported,
    always_on_top_from_ewmh_state,
};
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use x11rb::{
    errors::ReplyError,
    protocol::xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
    xcb_ffi::XCBConnection,
};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_SUPPORTED,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_ALLOWED_ACTIONS,
        _NET_WM_ACTION_ABOVE,
    }
}

pub(super) fn native(window: &Window, on: Option<bool>) -> AlwaysOnTopResult {
    let Ok(window_handle) = HasWindowHandle::window_handle(window) else {
        return AlwaysOnTopResult::Unavailable;
    };
    let RawWindowHandle::Xcb(handle) = window_handle.as_raw() else {
        // Wayland has no equivalent for a normal xdg-shell toplevel.
        return AlwaysOnTopResult::Unavailable;
    };
    let Ok(display_handle) = window.display_handle() else {
        return AlwaysOnTopResult::Unavailable;
    };
    let RawDisplayHandle::Xcb(display) = display_handle.as_raw() else {
        return AlwaysOnTopResult::Unavailable;
    };
    let Some(connection) = display.connection else {
        return AlwaysOnTopResult::Unavailable;
    };
    // GPUI owns this connection. Keep the wrapper within the display-handle borrow
    // and use only request/reply operations so GPUI retains the event queue.
    let Ok(connection) =
        (unsafe { XCBConnection::from_raw_xcb_connection(connection.as_ptr(), false) })
    else {
        return AlwaysOnTopResult::Failed;
    };
    request(&connection, handle.window.get(), on).unwrap_or(AlwaysOnTopResult::Failed)
}

fn atom_list(
    connection: &XCBConnection,
    window: u32,
    property: Atom,
) -> Result<Option<Vec<Atom>>, ReplyError> {
    let property = connection
        .get_property(false, window, property, AtomEnum::ATOM, 0, u32::MAX)?
        .reply()?;
    if property.type_ != Atom::from(AtomEnum::ATOM) {
        return Ok(None);
    }
    Ok(property.value32().map(Iterator::collect))
}

fn request(
    connection: &XCBConnection,
    window: u32,
    on: Option<bool>,
) -> Result<AlwaysOnTopResult, ReplyError> {
    let atoms = Atoms::new(connection)?.reply()?;
    // The window's root is authoritative on multi-screen X servers.
    let root = connection.get_geometry(window)?.reply()?.root;
    let supported = atom_list(connection, root, atoms._NET_SUPPORTED)?.unwrap_or_default();
    let allowed = if supported.contains(&atoms._NET_WM_ACTION_ABOVE) {
        atom_list(connection, window, atoms._NET_WM_ALLOWED_ACTIONS)?
    } else {
        None
    };
    if !always_on_top_ewmh_supported(
        &supported,
        atoms._NET_WM_STATE,
        atoms._NET_WM_STATE_ABOVE,
        allowed.as_deref(),
        atoms._NET_WM_ACTION_ABOVE,
    ) {
        return Ok(AlwaysOnTopResult::Unavailable);
    }
    let read_state = || {
        let state = atom_list(connection, window, atoms._NET_WM_STATE)?.unwrap_or_default();
        Ok::<_, ReplyError>(always_on_top_from_ewmh_state(
            &state,
            atoms._NET_WM_STATE_ABOVE,
        ))
    };
    let current = read_state()?;
    let Some(on) = on.filter(|on| *on != current) else {
        return Ok(current.into());
    };
    let message = ClientMessageEvent::new(
        32,
        window,
        atoms._NET_WM_STATE,
        always_on_top_ewmh_message(atoms._NET_WM_STATE_ABOVE, on),
    );
    connection
        .send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            message,
        )?
        .check()?;

    // The WM processes the message on a separate connection. Give it a short
    // window to publish the result before the synchronous setter reports failure.
    let deadline = Instant::now() + Duration::from_millis(50);
    loop {
        let actual = read_state()?;
        if actual == on || Instant::now() >= deadline {
            return Ok(actual.into());
        }
        // TODO(foreground-blocking): The setter sleeps while polling the window manager. Use an asynchronous timer.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): X11 state polling"
        )]
        std::thread::sleep(Duration::from_millis(5));
    }
}
