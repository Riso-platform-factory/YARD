# The Tray Icon

An extension can put one icon in the menu bar (macOS), the notification area (Windows), or the status area (Linux), with a menu of actions.

```rust
use gpui::{App, MenuItem};
use yard_shell::{Extension, NewWindow, Tray, TrayError, TrayIcon};

fn show(ext: &Extension, cx: &mut App, png: &[u8]) -> Result<(), TrayError> {
    ext.set_tray(
        Tray::new(TrayIcon::png(png))
            .tooltip("Notes")
            .menu(vec![MenuItem::action("New Window", NewWindow)]),
        cx,
    )
}
```

- **One icon for the application:** the first extension to set it owns it; setting it again from the same extension replaces the icon and menu; `remove_tray` frees it. Errors: `AlreadyOwned`, `InvalidIcon` (a PNG of at most 256 × 256), `Unavailable`, `Failed`.
- **Menu:** actions, separators, submenus, checked and disabled items. An action runs in the window it was meant for, or the active one, or at the application level.
- `on_tray_activate` runs when the icon itself is activated: on macOS when its menu is empty, on Windows on a left click.
- `TrayIcon::png(..).template(true)` lets macOS tint the icon for light and dark menu bars.
- **Keep running:** the tray does not keep the application alive by itself; call `ext.set_keep_alive(true, cx)` after setting it and `false` after removing it (see [Windows and Quitting](./windows-and-quitting.md)).

## Systems

- **macOS:** the menu opens on click.
- **Windows:** left click activates, right click opens the menu; the icon comes back when Explorer restarts.
- **Linux:** StatusNotifierItem with a D-Bus menu; without a watcher (some desktops need an extension), `set_tray` returns `Unavailable`.

## Logging

`tray-set{extension, items}`, `tray-remove{extension}`, `tray-activate{extension}`, `tray-menu-action{extension, action}`. The contract is [`tray.md`](../development/tray.md).
