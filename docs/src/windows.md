# Windows

<p><img src="images/tours/window_tour.gif" alt="Window tour: Open the modal layer, then dismiss it with Escape" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Window</b>: Open the modal layer, then dismiss it with Escape.</sub></p>

An application built on YARD draws each window around a fixed shell frame: a title bar at the top, a body in the middle, and an optional status bar at the bottom. Users can open multiple windows, rearrange each independently, and have all open windows restored on the next launch.

## Title Bar

Every window draws its own title bar using the active theme's title bar background. Its height is `1.75rem` with a minimum of `34px`, scaling with the UI font size (not UI density). On Linux the bar of an inactive window uses the theme's inactive title bar background.

The title bar has three groups laid out horizontally: `left`, `center`, and `right`. Extensions add [items](./layout.md#bar-items) to them. The left group ends with the left side bar's toggle. The right group starts with the right side bar's view icons and ends with its toggle (see [The Window's Regions](./layout.md#the-windows-regions)). When nothing is shown in `center`, the middle of the title bar displays the window title (by default, the product name; applications can override it with `yard_shell::set_window_title(cx, title)`).

Window controls and interactions follow the operating system:

- **macOS:** A transparent system title bar with traffic-light buttons at `(9, 9)`. Space is reserved on the left for the traffic lights unless the window is fullscreen. Double-clicking the bar performs the system title bar action (zoom or minimize). Dragging blank space in the bar moves the window; dragging a tab or an item does not.
- **Linux:** The user chooses who draws the window's frame, in Settings → Appearance or with `"window": { "decorations": "client" }` (the default) or `"server"`; a change applies at once to every open window, and the desktop may not offer the one asked for. With a frame of the system, YARD draws no corners, shadow, or window buttons, and its title bar stays below the system's. Otherwise client-side decorations draw rounded corners and window buttons according to the desktop's button layout, and follow a change of that layout at once. The edges and corners of the frame resize the window, and the pointer shows it exactly where a drag would. On Wayland the text can be drawn with subpixel smoothing; on X11 it cannot, since there the window must be transparent for its shadow and corners. Dragging the bar moves the window; clicking an item in the bar interacts with the item.
- **Windows:** Drawn minimize, maximize/restore, and close buttons appear on the right (hidden in fullscreen), as tall as the bar and at least 32 px, and the close button is the system's red under the pointer. The bar acts as the native window drag area.

## Status Bar

The status bar sits across the bottom of the window below the body, with three horizontal groups: `left`, `center`, and `right`, as in the title bar. Extensions add [items](./layout.md#bar-items) to them; a lower order is drawn first. As in the title bar, the `center` items sit in the middle of the bar when they fit there without reaching a side's items; otherwise they move aside, staying between the two sides. The left side and the center shrink and clip if space runs short; the right side never shrinks. Padding and spacing follow the active [UI density](./themes.md#ui-density).

When no slot has any visible item, the status bar is not drawn and takes no space, so the body extends to the bottom of the window.

## Menu Bar

The application's composition root supplies the native menu bar with `yard_shell::set_menus(cx, Vec<gpui::Menu>)`. Entries run actions and display their bound keys. The sample application includes:

- **Application menu** (`<Product Name>`): Quit (`cmd-q` on macOS, `ctrl-q` on Linux and Windows). Global `yard::Quit` works even when no window is open.
- **File:** New Window (`cmd-shift-n` on macOS, `ctrl-shift-n` on Linux and Windows).
- **View:** Zoom, Hide Node, Select Next Tab, Select Previous Tab, and Focus Left/Right/Up/Down.

## Multiple Windows

Each open window owns its own [layout](./layout.md) tree, user layers, active [named layout](./layout/named-layouts.md), zoom state, tab selections, focus, and component views. Rearranging, zooming, or resetting one window does not affect other windows.

- Open a new window with `cmd-shift-n` (macOS), `ctrl-shift-n` (Linux and Windows), **File > New Window**, or the [Command Palette](./command-palette.md) (`yard::NewWindow`).
- The composition root registers how new windows are opened via `yard_shell::set_window_opener(cx, open)`. If `yard::NewWindow` runs with no opener registered, it is refused with a once-only `WARN`.
- If a new window cannot be opened, the error is logged and a toast in the active window says so; the application and its other windows keep running. Only the first window of a start panics when it cannot open.
- A new window starts with the default layout (`yard.default`) and an empty user layer.
- Closing a window drops its views. Closing the last open window keeps its session and node state; the application then stays running by default on macOS and quits on Linux and Windows, unless the application's last-window policy or an extension's keep-alive says otherwise, and reopening restores that window ([Windows and Quitting](./building/windows-and-quitting.md#after-the-last-window)). Any shell call that requires an open window while none is open is refused with an `INFO` log (`no window`).

## Window Bounds and Session Restore

YARD remembers window positions, sizes, and layouts across restarts in the application's data directory (both `window.json` and `session.json` use format `"version": 1`):

- **`window.json`** stores the main window's `display` (display UUID string) and `bounds` (`state` as `"windowed"`, `"maximized"`, or `"fullscreen"`, plus `x`, `y`, `width`, and `height` in points). Updates are debounced by `100ms` and flushed on quit.
- **`session.json`** stores every open window in order (main window first) under `windows`. Each entry holds `bounds` (`state`, `x`, `y`, `width`, `height`), optional `display` UUID, active named `layout`, and per-layout user `layers`. Updates are debounced by `100ms` and flushed on quit. A window's bounds are recorded only while the window is active, or when none are recorded yet; a change while it is inactive is ignored, and the session keeps the last recorded bounds of each window. Closing a window removes it from the session, except the last window, which remains so it reopens on the next start.
- **`state.json`** stores per-window component state, selected tabs, and zoom state in the same window order as `session.json`.

For a maximized window, both files keep the windowed bounds it returns to when it is unmaximized, not the screen it fills. The window reopens maximized and still returns to those bounds:
- On Linux X11, GPUI reports the screen as a maximized window's bounds and keeps no restore rectangle, so YARD keeps the last windowed bounds itself, starting from the saved ones (#234).
- GPUI does not open a window maximized on X11 or Windows, so YARD maximizes it itself: on X11 right after the window is activated, and on Windows when the window is first shown (#229).

On startup, a usable `session.json` (valid version `1` with at least one window) takes precedence over `window.json` and `layout.json`, reopening every window in order with its saved bounds, named layout, and user layers. If `session.json` is missing, unreadable, empty, or uses an unsupported version, YARD falls back to opening a single window using `window.json` and `layout.json`. If the saved display is no longer connected, or an entry names none, the window keeps its saved size and state and opens on the primary display, moved by as little as needed to lie inside its visible area; a size larger than that area is cut to it.

## Overlays: Modals, Toasts, and Prompts

Three layers sit above the window body:

- **Modals:** One modal can be open per window at a time. Opening a different modal type replaces the active modal; toggling the same type closes it. A modal takes keyboard focus, optionally dims the window behind it, and closes on `escape` (`yard::Dismiss`), clicking outside, or toggling again. Closing restores focus to the previously focused element. A modal may refuse to close for `escape`, a click outside, a toggle, or another modal, for example to ask about unsaved changes first ([Extensions](./building/extensions.md#overlays-toasts-modals-prompts-and-file-dialogs)); it then stays with its state and focus, and the other modal does not open. A modal never leaves its window: the body of `yard_ui::Modal` scrolls between its header and footer, and a control that takes focus by keyboard is scrolled into view.
- **Toasts:** Short non-focus-stealing notifications (`info`, `warning`, or `error`) shown one at a time over the window, optionally carrying one action button. A new toast waits until the visible one leaves, and errors go before the others. A toast dismisses automatically after `10s`, an error after `30s`; hovering pauses the timer and resumes with at least `800ms` remaining. A toast can also be dismissed with its close button, a middle click, or by triggering its action. A long message wraps and scrolls inside the toast, and an error has a button that copies it. See [the toast queue](./development/feedback.md#the-toast-queue).
- **Prompts:** Native operating system confirmation dialogs with a message, optional detail text, and answer buttons. The extension's callback receives a zero-based answer index (`Some(usize)`) or `None` if the prompt goes away without an answer (for example, if code closes its window). On macOS, prompts queue one at a time per window, `Return` chooses the first button, and `Escape` chooses a button named `Cancel`. On Linux YARD draws the prompt: long text scrolls inside it with the answers always visible, its detail can be copied, and the arrow keys, `Home`, and `End` move between the answers.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `window-frame` | — | Creating the window's frame nodes (`window`, `title_bar`, `body`, `status_bar`) |
| `window-new` | — | Opening a new window via `yard::NewWindow` |
| `window-close` | `window` | Window released and cleaned up |
| `menus-set` | `count` | Setting native application menus |
| `app-quit` | — | Running global `yard::Quit` |
| `window-bounds-save` | `state` | Writing `window.json` |
| `window-bounds-restore` | `file` | Reading `window.json` on startup |
| `session-save` | `windows` | Writing `session.json` |
| `session-restore` | `file` | Reading `session.json` on startup |
| `modal-show` | `modal` | Opening a modal |
| `modal-hide` | `modal`, `reason` | Closing or replacing a modal |
| `toast-show` | `kind` | Showing a toast |
| `toast-hide` | `kind`, `reason` | Hiding, expiring, or replacing a toast |
| `toast-action` | `kind`, `label` | Running a toast's action button |
| `prompt` | `level`, `buttons` | Showing a native prompt until answered or dismissed |
