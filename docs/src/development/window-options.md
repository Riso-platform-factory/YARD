# window-options: window sizes, full screen, always on top, and a title per window

<p><img src="../images/tours/window_options_tour.gif" alt="Requesting a small window and reading the completion status" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Window options</b>: Open a small window and read Window opened. In a native run a 480 by 320 window opens beside this card.</sub></p>

An application chooses how big its windows open and how small they may get, lets the user go full screen and keep a window above others, and names each window after what it shows. YARD opens every window the same way: no minimum, GPUI's default size, one title for the whole application, and no full-screen command of its own. `window-options` adds application defaults, options per window, a full-screen command, an always-on-top command, and a title per window.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `WindowOptions` (`window_bounds`, `window_min_size`, `titlebar`), `toggle_fullscreen`, `is_fullscreen`, `set_window_title`, `set_window_edited`, the native window handles, and each backend (Apache-2.0);
- Zed's window options (a 360 × 240 minimum), `ToggleFullScreen` and its keys, its title from the project, and the edited marker, as design only (GPL);
- YARD's `yard_app` startup and window opener, `window_bounds` and `session` (saved placement), the title, the app menus, close-guard's edited state, and the extension handle;
- Electron `BrowserWindow`, Tauri window config, Qt `QWindow`, WinUI `AppWindow`; AppKit window levels, Win32 `SetWindowPos`, EWMH `_NET_WM_STATE_ABOVE`, and Wayland's `xdg-shell`.

## What the pinned GPUI can and cannot do

- Minimum and initial size are set when a window is created; GPUI has no call to change the minimum later, so YARD's sizes are creation-only.
- GPUI has no "always on top" for a normal window. YARD sets it through the native window handle: an AppKit window level on macOS, `HWND_TOPMOST` on Windows, and `_NET_WM_STATE_ABOVE` on X11 when the window manager supports it. Wayland's protocol has no such request, so there, and on X11 without it, it is reported unavailable, never faked.
- On X11 at the pin, a full-screen window reports ordinary bounds; YARD asks `is_fullscreen()` itself when it saves placement.
- On X11, YARD queries the selected screen's monitors (RandR) and `_NET_WORKAREA` itself, because GPUI's display is the whole X screen; an initial window is fitted inside the work area of the monitor that contains it. An empty `WAYLAND_DISPLAY` with `DISPLAY` set counts as X11, as GPUI decides.
- The edited marker is drawn only by macOS (the dot in the close button); other systems show none, as today.
- On Windows the mouse pointer stays visible while the user types. GPUI hides it during key handling, and on Windows that re-enters its own hit test and logs a borrow error, so YARD sets `CursorHideMode::Never` there. `TODO(gpui-windows-cursor-hit-test)`, [YARD#218](https://github.com/Riso-platform-factory/YARD/issues/218).

## Sizes

- **Application defaults:** `Application::window_defaults(WindowDefaults { initial_size, min_size })` at startup, in logical pixels, both optional. Without them, windows open as today.
- **Per window:** `Extension::open_window(cx, WindowOptions { initial_size, min_size, title, always_on_top })`, all optional, through the shell's normal opening path (session, layout, title, close guards). Per-window values override the application's. Invalid options are refused at once; otherwise it returns a task that resolves when the window exists, with its handle or the platform's refusal (as a typed error without the system's text). Production startup installs it.
- **Application code:** `yard_app::open_window` returns a `Task` that resolves to the window's handle once the window exists (GPUI opens windows asynchronously), and `yard_app::try_open_window` is its fallible form, a `Task` of the handle or a `WindowOpenError`. Startup reports an invalid configured size as a `WARN` and opens with the defaults instead of panicking.
- **Which size a window gets:** explicit bounds from the application, then its saved placement, then the per-window initial size, then the size of the active window, then the application's initial size, then GPUI's default. So a new window looks like the one it was opened from. When neither explicit bounds, a saved placement, nor a per-window size say otherwise, it is also maximized when the active window is, with that window's restored size as its own; full screen is never taken over. An invalid size (zero, negative, not finite) is refused with a typed error; an invalid saved placement is ignored.
- **Nothing configured, nothing changed:** with no application default and no per-window value, every opening path (first window, new window, session restore of several windows, reopening a kept window, explicit bounds with a saved display) passes the same bounds and display to GPUI as before. There are two exceptions: a saved placement whose display is gone or not named is fitted (next rule), and a new window opened from a maximized or full-screen one gets its state and size from YARD (previous rule).
- **Fitting the screen:** a configured size, or a restored one when a minimum is configured or its display is gone, is fitted to the visible area of its display (computed from the free space, so fractional scale factors never invert the bounds); a saved size below the minimum grows to it, keeping the title bar reachable. A minimum larger than the visible area is reduced to it, with a `WARN`. The first window opens centred; later ones cascade from the active window as today. Wayland chooses the placement itself.

- **A new application** from `cargo xtask new-app` sets a minimum of 360 × 240, as Zed does, so its windows cannot shrink to almost nothing. YARD itself sets none.

## Full screen

- `yard::ToggleFullScreen`, bound to `ctrl-cmd-f` on macOS and `f11` on Windows and Linux, acts on the window it is sent to, using the system's own full screen (on macOS, the native full screen in its own Space).
- **Menus:** on Windows and Linux, View has **Enter Full Screen** or **Exit Full Screen**, from the window's real state. On macOS, AppKit adds its own **Enter Full Screen** item to View; YARD does not add a second one.
- A full-screen window is saved as full screen with its last normal size, and reopens that way; leaving full screen returns to that size.
- A request while a change is still in progress is ignored. A change the system never confirms ends after 2 seconds as `unconfirmed`, and closing the window during a change ends it as `closed`; either way the next request works.
- While a change is in progress, the bounds the system reports in passing (X11 can resize before it says the window is full screen, and the reverse when leaving) are never saved as the window's normal size.

## Always on top

- `yard::ToggleAlwaysOnTop`, with no default key, and a checkable **Always on Top** item in the Window menu, checked from the active window's real state.
- `ext.set_always_on_top(window, on, cx)` returns the result: on, off, or unavailable. Where it is unavailable, the menu item is disabled and says so to screen readers.
- It is not saved; an application that wants it again sets it when it opens the window.
- It keeps the window above normal windows; it does not promise to stay above system interface, other always-on-top windows, or other Spaces.
- **macOS menu:** AppKit's native Window menu shows the same check and disabled state as the drawn one. GPUI applies a menu item's state only when the menus are set, so YARD sets the menus again when the active window changes and after each change of the state.
- **Only where it can act:** without the always-on-top part installed, there is no **Always on Top** item in any menu and no `yard::ToggleAlwaysOnTop` command in the command palette.
- **Read back:** after asking, YARD reads the window's state back on every system. If the state differs from what was asked, the result is `failed` with a `WARN`, never `on` or `off`. On macOS the native calls run only on the main thread; off it the result is `failed` (or `unavailable` for a query).
- **X11 support:** it is available when the window manager lists `_NET_WM_STATE` and `_NET_WM_STATE_ABOVE` in `_NET_SUPPORTED`. A window's `_NET_WM_ALLOWED_ACTIONS` is consulted only when the window manager also lists `_NET_WM_ACTION_ABOVE`. A property that is not of type `ATOM` counts as absent. An X11 window under XWayland is treated like any X11 window: its window manager answers for it, and the read-back reports what really happened.

## The window's frame on Linux

- **The setting `window.decorations`,** `"client"` (the default) or `"server"`, says who draws the frame: the application or the system. It exists on Linux and FreeBSD only; on macOS and Windows neither the Settings page nor the schema knows it. Zed has the same choice and asks for a restart; YARD asks every open window at once.
- **The system decides.** GNOME on Wayland has no server decorations, and X11 without a compositor has no client ones. YARD always draws from the state GPUI reports (`Window::window_decorations`), never from the setting.
- **Logging:** a change opens `window-decorations{decorations, windows}` with the debug line `requested`; the line `window options` of a new window carries the value.

## Title per window

- `ext.set_window_title(window, title, cx)` gives one window its own title; `ext.reset_window_title(window, cx)` returns it to the application's title. The application-wide `yard_shell::set_window_title` stays the default for windows without their own.
- An empty or blank title falls back to the application's title. The native title, the drawn title, and the window's accessible name stay the same; the accessible name is the full title even when the drawn one is cut.
- The latest call for a window wins.
- A title with a NUL character is refused (the native title APIs cannot carry it), at open and later.
- The title a window opens with is passed to GPUI when the window is created, so the native title and the accessibility tree start with it. GPUI's accessibility adapter keeps the name it was created with in the snapshot it gives a screen reader that connects later; a rename reaches screen readers through the tree's updates (`TODO(window-options-a11y-title)`: the snapshot follows renames, unblocked by GPUI).

## Logging

| Group | When |
|---|---|
| `window-open` | a window opens (the group starts before its placement is chosen and the bounds restored); one `debug` line inside it carries `source`, `width`, and `height` once they are known, since the lifecycle trace keeps a group's fields as they were when it opened (`source` is where its size came from: `explicit`, `saved`, `window`, `active`, `application`, `default`); fitting or a reduced minimum is a `WARN` with a fixed reason |
| `window-fullscreen{window, entering}` | full screen is asked for; it ends with a `debug` line carrying the result |
| `window-always-on-top{window, on}` | always on top is asked for; it ends with a `debug` line carrying `result` (`on`, `off`, `unavailable`, `failed`) |
| `window-title-set{window, own}` | a window's title is set or reset |

No title set by the application or an extension appears in any line: titles can carry file names, projects, or people. The product's name is product identity, not such a title, and may appear (for example in the startup banner). The current trace of the application title is removed. Sizes are logical pixels; `window` is GPUI's window id.

## Tests

- **Sizes:** each source in order, per-window over the active window over the application, a maximized and a full-screen active window, invalid sizes refused, saved placement smaller than the minimum, a minimum larger than the screen, a missing display, cascades, and the no-configuration baseline unchanged.
- **Full screen:** the action and its keys on one of two windows, the menu item and its text from the state, a change in progress, saving and restoring a full-screen window (including X11's ordinary bounds).
- **Always on top:** on, off, unavailable, and failure through a fake native seam; a read-back that differs from the request; the checked and disabled menu states and their accessibility; the check following the active window, in the drawn menu and in the menus given to GPUI (`get_menus`); no item and no command without the part; the X11 support rule (with and without `_NET_WM_ACTION_ABOVE`); `Menu::description` in `yard_ui`; nothing saved; and, in the logging file, `failed` as a `WARN` with no `ERROR`, and the open-time request logged without its title.
- **Title:** own title, reset, blank, the application title changing underneath, a page that takes the drawn centre, the accessible name, two windows apart, and no title in any log line.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/window_options_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Window options** tab, opened from the Tours list or with **Tours: Open Window options**; it does nothing until the tab is first selected, and `WINDOW_OPTIONS_TOUR=<case>` opens the tab on that case at startup. It changes no system setting, display, or window manager rule; each run uses a fresh `YARD_HOME`.

| Case | What it shows |
|---|---|
| `sizes` | Opens windows with their own initial and minimum sizes; drag them down to their minimum. |
| `fullscreen` | Enter and leave full screen from the menu and the key; the restored size. |
| `topmost` | Two windows; Always on Top from the menu and from a button; the check follows the active window; unavailable where the system cannot. |
| `titles` | A title per window, a reset, a blank title, and the accessible name. |

## Stages

Done. `yard_shell/window_options` (the per-window API, full screen and always on top, the native seam, and the titles) and `yard_app/window_creation` (the opener with options) were written in `src/dev/` and promoted (`47810e4`); production startup installs the opener and always on top. The fakes for tests (the creation observer and refusal, the visible area, the full-screen driver) do nothing outside tests. The production parts it changed were stamped after review: `yard_app/startup` (`window_defaults` and the size resolution), `yard_shell/shell` (the actions, menus, and titles), `yard_shell/window_bounds` and `yard_shell/session` (saving full screen with `is_fullscreen()`), `yard_shell/menu_bar` (checkable and disabled rows), `yard_ui/menu` (a row's description for screen readers), `yard/menus` and `command_palette/palette` (the new item and command), and the `yard_shell` locales.

## Parts

- **A:** sizes: application defaults, `open_window` with options, fitting and the minimum.
- **B:** titles per window.
- **C:** full screen: the action, keys, menu, and saving.
- **D:** always on top: the native seam, the action, the checkable menu item.
- **E:** the tour.

## Not in this slice

- Changing the minimum after a window opens, maximum or locked sizes, and sizes in `product.toml`.
- macOS simple full screen as a setting, picture-in-picture, and Wayland layer-shell overlays.
- Saving always on top or titles, staying above other Spaces, and a drawn edited marker on Windows and Linux.
