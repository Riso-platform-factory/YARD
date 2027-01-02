# tray: an icon in the menu bar or notification area, with a menu of actions

<p><img src="../images/tours/tray_tour.gif" alt="Tray: Show, update and remove the memory tray icon. In a native run the system tray shows the icon and its updated menu outside the window." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>System tray</b>: Show, update and remove the memory tray icon. In a native run the system tray shows the icon and its updated menu outside the window.</sub></p>

Many desktop applications keep an icon where the system shows status:
- the menu bar's right side on macOS;
- the notification area of the taskbar on Windows;
- a StatusNotifierItem shown by the desktop's tray on Linux.

The icon shows that the application is running. Its menu reaches the application's actions even when no window has focus.

This slice lets one extension put such an icon up, with a tooltip and a menu built from the same `gpui::MenuItem`s as the application menu, and be told when the user clicks it.

GPUI has no tray support at Zed rev `ddb90e5`, and Zed has none. YARD calls each system directly, as `yard_shell/secrets` does:
- **macOS:** `NSStatusBar` and `NSMenu` through `objc2-app-kit`, already in `Cargo.lock`.
- **Windows:** `Shell_NotifyIconW` and a popup menu through the `windows` crate, already in `Cargo.lock`.
- **Linux:** the StatusNotifierItem and dbusmenu D-Bus interfaces through `ksni` 0.3 with its `async-io` feature, over the `zbus` already in `Cargo.lock`. No GTK is involved. `ksni` is under the Unlicense, a public-domain dedication compatible with YARD's GPL; the user approved this dependency.

Electron's `Tray` and Tauri's `TrayIconBuilder` were read for comparison. The sources are in the proposal.

## What an extension writes

```rust
let icon = include_bytes!("../assets/tray.png"); // a small PNG, black on transparent for a macOS template image
ext.set_tray(
    Tray::new(TrayIcon::png(icon).template(true))
        .tooltip("Notes is running")
        .menu(vec![
            MenuItem::action("New Note", NewNote),
            MenuItem::separator(),
            MenuItem::action(t_with(cx, "yard_shell.tray.show", &[("name", "Notes")]), yard_shell::ShowApp),
            MenuItem::action(t(cx, "yard_shell.tray.quit"), yard_shell::Quit),
        ]),
    cx,
)?;
ext.on_tray_activate(cx, yard_shell::show_app);
let keep_alive = ext.clone();
ext.on_tray_status(cx, move |status, cx| {
    keep_alive.set_keep_alive(status == TrayStatus::Shown, cx);
});
```

- **`Extension::set_tray(tray: Tray, cx: &mut App) -> Result<(), TrayError>`** puts the icon up, or replaces the icon, tooltip, and menu of the extension's own icon. It never waits for the system. On Linux `Ok` means that the icon is accepted; whether a tray shows it is its status.
- **`Extension::remove_tray(cx: &mut App)`** takes it down. It does nothing if this extension has no icon.
- **`Extension::on_tray_activate(cx, handler: impl Fn(&mut App) + 'static)`** registers one handler, which runs when the user activates the icon. A second registration by the same extension replaces the first, with a `debug` line.
- **`yard_shell::show_app(cx: &mut App)`**, and the action **`yard::ShowApp`** that calls it, bring the application forward with one window:
  - the active window, else the one that was active last, else the first open one; with no window open, `yard_shell::reopen` opens one;
  - it runs after the current update, since a menu's action may still be updating the window it chose;
  - it works without a tray: `yard_shell::init` starts to remember which window was active, and a menu's action without a window of its own uses the same order.
- **The labels** `yard_shell.tray.show` ("Show {name}") and `yard_shell.tray.quit` ("Quit") are in `yard_shell`'s catalog, so each application does not translate them again.
- **`Extension::tray_status(cx: &App) -> Option<TrayStatus>`** says whether the system shows the icon; `None` when this extension has no icon.
- **`Extension::on_tray_status(cx, handler: impl Fn(TrayStatus, &mut App) + 'static)`** registers one handler for its changes; a second registration by the same extension replaces the first.
- **`TrayStatus`** (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`):
  - `Shown`: the system's tray took the icon;
  - `Waiting` (Linux only): no tray has taken it yet, or the tray went away. The icon appears by itself when a tray starts;
  - `Failed` (Linux only): the session bus cannot be reached, or the tray refused the icon. The next `set_tray` tries again.
- **`Tray`** has an icon, an optional tooltip, and a menu (`Vec<gpui::MenuItem>`, empty by default).
- **`TrayIcon::png(bytes)`** is a PNG, decoded with the `image` crate the workspace already has. `.template(true)` marks it as a macOS template image, drawn in the menu bar's own colour. It is ignored elsewhere.
- **`TrayError`** (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Display`, `Error`), with fixed texts:
  - `AlreadyOwned` ("another extension owns the tray icon");
  - `InvalidIcon` ("tray icon is not a valid PNG");
  - `Unavailable` ("no tray on this desktop");
  - `Failed` ("tray icon failed").

## The rules

- **One icon per application.** The first extension to call `set_tray` owns it until it calls `remove_tray`. Another extension's `set_tray` is `AlreadyOwned`. A menu bar has little room, and users expect one icon per application.
- **The icon** must decode as a PNG of at most 256×256 pixels (`InvalidIcon`). The system scales it to its size: 18 points high in the macOS menu bar, the small-icon size on Windows (`SM_CXSMICON`, which follows the DPI), and the size the Linux tray asks for.
- **The menu** takes `MenuItem::action`, `separator`, and `submenu`. An action item's checked and disabled states are shown when `gpui::MenuItem` carries them. An action item with an `os_action` is still an action, and is dispatched like the others. Any other kind of item, such as a system menu (`MenuItem::os_submenu`, the macOS Services menu), is left out, with an `info` line.
- **Choosing a menu item dispatches its action**, as the application menu does:
  - to the active window if there is one;
  - otherwise to the open window that was active most recently, since clicking the tray often takes activation away from every YARD window (the taskbar on Windows);
  - otherwise to the first open window;
  - otherwise to the application.

  So `yard_shell::Quit` and an extension's window actions both work. The dispatch runs on the UI thread, after the system's menu callback has returned.
- **Activation:**
  - On Windows, a left click activates and a right click opens the menu.
  - On Linux, the tray's activate request activates. The menu is published over dbusmenu, and the desktop's tray shows it (KDE, and GNOME with the AppIndicator extension, both do). The StatusNotifierItem `ContextMenu` call, which asks the item to draw its own menu, is not supported: `ksni` answers it with an error.
  - On macOS, a click opens the menu when there is one, as the system does. With an empty menu, a click activates.
- **At quit** the icon is removed, and from then on `set_tray` returns `Unavailable`, so nothing that runs later at quit can put it back. On Windows the icon is put back when Explorer restarts (the `TaskbarCreated` message), redrawn at the current DPI.
- **A stale menu never runs a newer action.** Each `set_tray` gives every item a new identity on every system, so a menu that was open before an update, or an event still queued from it, is ignored.
- **The shell tracks the most recently active window** for this: each YARD window, when it becomes active, becomes the most recent one, and a closed window is forgotten. On Windows the window active at the click is used first when there was one.
- **Labels render the same on every system:** `&` is escaped on Windows, and `_` on Linux, where both mark a keyboard accelerator. A non-square icon keeps its aspect ratio.
- **The status:**
  - Just after `set_tray` it is `Shown` on macOS, on Windows, and with the memory backend, and `Waiting` for a new icon on Linux. An update keeps the status it had; after `Failed` it is `Waiting` again.
  - The handler runs after `set_tray` has returned: once for the status of a new icon that is not `Waiting`, then once for each change.
  - No status arrives for an icon that was removed. A status belongs to the icon and not to one of its menus, so an update never loses one.
- **Linux without a tray:** with no StatusNotifierWatcher on the session bus (GNOME without the AppIndicator extension, most CI), or before the panel has started, the status is `Waiting`. The icon and the menu that were set last are shown when a tray starts, and again after the panel restarts.
- **Linux never blocks the application:** one background task per icon talks to the session bus. When several icons or menus are set while it waits, only the last is applied. A tray that takes the registration and never answers leaves the status at `Waiting`; `set_tray`, `remove_tray`, and quit go on. Quit waits for the task only within GPUI's own limit for quit work.
- **Before the tray backend is set up** (`yard_shell::set_tray_backend`), `set_tray` returns `Unavailable` with one `ERROR` per application.

## Setup and tests

- **`yard_shell::set_tray_backend(cx, TrayBackend::system(product_name))`** is called once at startup. The product name is the Linux item's title and the tooltip default.
- **`TrayBackend::memory()`** is for tests. It records the current icon (its size and template flag), tooltip, and menu (labels, action names, separators, submenus). `simulate_activate()`, `simulate_menu(path)`, and `simulate_status(TrayStatus)` deliver events through the same path as the system backends, and `fail_next(TrayError)` injects a failure. It is `Clone`, and clones share one state. It exists only with `yard_shell`'s `test-support` feature, which `yard_test` turns on; a released application does not hold it.
- **While the part is under review**, `review.rs` sets the system backend. **At promotion:**
  - `yard_app/startup` sets it from the product;
  - `yard_test/harness` sets a memory backend in `TestApp::boot`, through `yard_app::init_with_backends`, which replaced `init_with_secret_store`.

  Both are shown and stamped again then.

## Logging

- **`tray-set{extension, items}`** surrounds `set_tray`: `debug` "shown" or "updated"; `info` "refused" with `reason` for `AlreadyOwned` and `InvalidIcon`; `warn` plus one `log::warn!` for `Unavailable` and `Failed`.
- **`tray-remove{extension}`**, `debug` "removed".
- **`tray-status{extension, status}`** around a delivered change of the status: `debug` "handled", or "no handler"; `warn` plus one `log::warn!` for `Failed`, with its reason. The first time that the desktop has no tray logs one WARN per icon ("no tray on this desktop yet"); a tray that restarts later adds nothing to the diagnostic log.
- **`tray-activate{extension}`** around a delivered activation: `debug` "handled", or "no handler".
- **`tray-menu-action{extension, action}`** around scheduling a chosen item's action: `debug` "dispatched" with `target` = `window`, `last active window`, `first window`, or `application`. GPUI runs a window's action just after, in the window's own `extension-action` group.
- **`app-show{target}`** around `show_app`: `target` = `window`, `last active window`, `first window`, or `reopened`; `debug` "shown"; `warn` plus one `log::warn!` when the window cannot be brought forward.
- Menu labels and the tooltip are the extension's own text and may be logged. Nothing else of the user's data passes through.

## Parts

- **`yard_shell/tray`** (`crates/yard_shell/src/dev/tray.rs`, declared in `src/dev.rs`):
  - `Tray`, `TrayIcon`, `TrayError`, `TrayStatus`, `TrayBackend` with its system and memory backends, and `set_tray_backend`;
  - the extension's methods, the rules, and the logging;
  - the system code for each OS in `#[cfg(target_os = …)]` sections.

  It adds to `yard_shell`'s dependencies, with the versions already locked except `ksni`:
  - `image` (workspace, PNG);
  - on macOS, `objc2`, `objc2-foundation`, and `objc2-app-kit` with the features it needs;
  - on Windows, the `windows` features for `Shell_NotifyIconW`, menus, and icons;
  - on Linux, `ksni` 0.3 with `default-features = false, features = ["async-io"]`.
- **Acceptance tests**, written first by a worker that does not write the code, against `TrayBackend::memory()`:
  - set, update, and remove;
  - ownership and `AlreadyOwned`;
  - `InvalidIcon` for non-PNG bytes and a 257-pixel PNG;
  - the recorded menu, including a submenu and a separator;
  - `simulate_menu` dispatching an action to a window, and `yard_shell::Quit` to the application;
  - `simulate_activate` reaching the handler, and "no handler";
  - each injected failure;
  - the missing-backend `ERROR`;
  - the status, its handler, and `simulate_status`;
  - on Linux, with a private `dbus-daemon` and a watcher of the test: absent, late, restarting, and one that never answers (`crates/yard_shell/tests/tray_linux_dbus.rs`);
  - in their own file, run 20 times: the groups, fields, and levels.
- **Test extension `examples/tray_tour`**, named in `review.rs`.
  - In `cargo run -p yard dev` it is the **System tray** tab, opened from the Tours list or with **Tours: Open System tray**; it does nothing until the tab is first selected, and `TRAY_TOUR=<case>` opens the tab on that case at startup.
  - With `TRAY_TOUR=1`, it places a card with buttons:
    - **Show tray:** an icon drawn in code and saved as a PNG, a template on macOS; tooltip "YARD tray tour"; menu "Say hello", a separator, a submenu "More" with "Inner", "New Window", and "Quit";
    - **Change menu:** adds "Again", and changes the tooltip;
    - **Remove tray**;
    - **Invalid icon:** shows `InvalidIcon`.
  - The card counts "Say hello", "Inner", and activations.
  - The README says what to look for on each system: macOS light and dark menu bars; Windows left and right click; Linux on KDE, and on GNOME with and without the AppIndicator extension.

## Known limits

- **GNOME shows no tray** without the AppIndicator extension. The status then stays `Waiting`, and an extension should not rely on the icon to bring the application back.
- **`Shown` on Linux means that the tray took the icon.** Whether the panel draws it cannot be asked: the known watchers always answer that they do.
- **macOS has no separate activation when there is a menu**: the click opens the menu, as for every status item.
- **The legacy X11 system tray (XEmbed)** is not supported, only StatusNotifierItem.
- **On Windows, the click-time window is resolved on the UI thread just before the popup opens.** If focus moves to another window in that moment, the action follows the usual order (active window, most recently active window, first window, application).

## Not in this slice

- Keeping the application running with no window, closing to the tray, and the macOS Dock's reopen. These are roadmap #30, `app-lifecycle`.
- A window or popover anchored to the icon.
- Balloon notifications. Notifications are `os-notifications` (#11).
- Icons on menu items, and radio groups (`gpui::MenuItem` has neither).
- A default icon from the product's build config. An extension gives its own PNG.
