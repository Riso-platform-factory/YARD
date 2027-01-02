# The Tray Icon

An extension can put one icon in the menu bar (macOS), the notification area (Windows), or the status area (Linux), with a menu of actions.

```rust
use gpui::{App, MenuItem};
use yard_i18n::{t, t_with};
use yard_shell::{Extension, Quit, ShowApp, Tray, TrayError, TrayIcon};

fn show(ext: &Extension, cx: &mut App, png: &[u8]) -> Result<(), TrayError> {
    ext.on_tray_activate(cx, yard_shell::show_app);
    let show = t_with(cx, "yard_shell.tray.show", &[("name", "Notes")]);
    let quit = t(cx, "yard_shell.tray.quit");
    ext.set_tray(
        Tray::new(TrayIcon::png(png))
            .tooltip("Notes")
            .menu(vec![
                MenuItem::action(show, ShowApp),
                MenuItem::action(quit, Quit),
            ]),
        cx,
    )
}
```

- **One icon for the application:** the first extension to set it owns it; setting it again from the same extension replaces the icon and menu; `remove_tray` frees it. Errors: `AlreadyOwned`, `InvalidIcon` (a PNG of at most 256 × 256), `Unavailable`, `Failed`.
- **Is it shown?** `set_tray` never waits for the system. `tray_status(cx)` is `Shown`, `Waiting` (Linux: no tray has taken the icon yet; it appears when one starts), `Failed`, or `None` without an icon. `on_tray_status(cx, |status, cx| …)` runs on each change.
- **Menu:** actions, separators, submenus, checked and disabled items. An action runs in the window it was meant for, or the active one, or at the application level.
- **Show the application:** `yard::ShowApp` in a menu, and `yard_shell::show_app(cx)` in code, bring the application forward with its active window, else the one used last, and open a window again when none is open. The labels "Show {name}" and "Quit" are in YARD's own catalog, as the example takes them; set the menu again when the language changes.
- `on_tray_activate` runs when the icon itself is activated: on macOS when its menu is empty, on Windows on a left click.
- `TrayIcon::png(..).template(true)` lets macOS tint the icon for light and dark menu bars.
- **Keep running:** the tray does not keep the application alive by itself. Follow its status, so that the application never runs without a window and without an icon, and call `set_keep_alive(false, cx)` after `remove_tray` (see [Windows and Quitting](./windows-and-quitting.md)):

```rust
let keep_alive = ext.clone();
ext.on_tray_status(cx, move |status, cx| {
    keep_alive.set_keep_alive(status == TrayStatus::Shown, cx);
});
```

## Systems

- **macOS:** the menu opens on click.
- **Windows:** left click activates, right click opens the menu; the icon comes back when Explorer restarts.
- **Linux:** StatusNotifierItem with a D-Bus menu; without a tray (some desktops need an extension, and a panel may start later) the status is `Waiting`, and the icon appears when a tray starts.

## Logging

`tray-set{extension, items}`, `tray-remove{extension}`, `tray-status{extension, status}`, `tray-activate{extension}`, `tray-menu-action{extension, action}`, and `app-show{target}` when the application is brought forward. The contract is [`tray.md`](../development/tray.md).
