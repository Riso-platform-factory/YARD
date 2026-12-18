# dock-taskbar: a badge, progress, and an attention request on the Dock and taskbar

<p><img src="../images/tours/dock_taskbar_tour.gif" alt="Dock taskbar: Set and clear the memory badge. A native run shows the badge in the system Dock or taskbar outside the window." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Dock and taskbar</b>: Set and clear the memory badge. A native run shows the badge in the system Dock or taskbar outside the window.</sub></p>

A mail or chat application shows its unread count on its icon, an export shows its progress there, and a finished task asks for attention while the window is in the background. GPUI can request attention, but it drops the request's id and has no badge or progress, and YARD exposes none of it. `dock-taskbar` adds them to the extension handle.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `request_user_attention` on macOS, Windows, and X11, the native window handles, and `Window::raw_window_handle` (Apache-2.0);
- YARD's tray (a native service with a memory backend), notifications (COM outside a GPUI borrow on Windows), `feedback` (badge text, reduced motion), app lifecycle, and `window-options`;
- AppKit `NSDockTile` and `requestUserAttention`, Windows `ITaskbarList3` (progress and overlay icons) and `FlashWindowEx`, the Unity `LauncherEntry` D-Bus API (KDE Plasma, Ubuntu Dock, Dash to Dock), EWMH `_NET_WM_STATE_DEMANDS_ATTENTION`, Wayland `xdg-activation`; Electron `setBadgeCount`, `setProgressBar`, `flashFrame`, Tauri, Qt.

## Badge and progress

- `ext.set_dock_badge(count, cx)` and `ext.set_taskbar_progress(progress, cx)` return a task with the result. `progress` is `None`, `Indeterminate`, `Normal(percent)`, `Error(percent)`, or `Paused(percent)`, with a percent from 0 to 100; 0 and `None` clear.
- **One badge and one progress for the application,** since macOS and Linux have one icon: the first extension that sets a slot owns it until it clears it; another extension's write is refused with `AlreadyOwned`.
- **macOS:** the badge label (`99+` above 99); progress drawn on the Dock tile over the application's icon (a track, a fill or a moving segment, distinct paused and error looks); with reduced motion the segment stands still; redrawing stops when progress ends.
- **Windows:** progress on the taskbar button; the badge as an overlay icon drawn by YARD (digits and `+`, `99+` above 99, readable at high DPI and in high contrast), on one stable taskbar window chosen by the shell; both are replayed when Explorer restarts or that window changes.
- **Linux:** the `LauncherEntry` API, only when a launcher that understands it owns the bus name and the application's desktop file is installed: the real count (the launcher formats it; counts above `i32::MAX - 1` are sent as `i32::MAX - 1`, since KDE Plasma accepts only values below the signed maximum) and known progress. Indeterminate, paused, and error progress, and everything without such a launcher, are unavailable.
- **On Linux,** `Submitted` means the session bus accepted the signal while a launcher owned the name (the signal has no receipt). If the launcher changes during the write, the new one gets the value replayed. Quit lets a write in progress finish before the clear, never cutting a message in half.
- **Windows target:** the taskbar window is the first live window whose button is ready (`TaskbarButtonCreated`); it is kept while it stays ready and eligible, and replaced (with a replay) when it is not. A failed write that leaves the button in an unknown state is repaired at the next usable moment.
- **Colors:** the drawn overlay and Dock tile take their colors from the theme's named roles (foreground, track, accent, error), and the system's own contrast colors under high contrast.
- **Results:** `Submitted` means the system received it (its own settings may hide it); `Unavailable(reason)` and `Failed(reason)` keep the last state that worked; `AlreadyOwned` and `InvalidProgress` (a percent above 100) are refusals that change nothing.

## Attention

- `ext.request_dock_attention(window, cx)` asks once, gently (an informational bounce on macOS, a bounded taskbar flash on Windows, the EWMH hint on X11, the launcher's urgent mark on Wayland where a launcher supports it); it returns a request or `AlreadyActive`, which is also the answer when what it would ask about is already active (the application on macOS and Wayland, the window on Windows and X11): the user is already there. It never raises or focuses the window.
- `ext.cancel_dock_attention(request, cx)`; the request also ends when the window is activated or closed, after a time limit, and on quit. A stale request never clears a newer one. A second request while one is active (from any extension, for any window) is `AlreadyActive`. On macOS and Wayland, where attention belongs to the application, activating any of its windows ends it; on Windows and X11 only the window asked about does. On Linux the urgent mark goes in the same `LauncherEntry` update as the badge and progress, in order.
- **Ending is immediate:** activation, close, the time limit, and cancel end the request at once; its clear goes ahead of writes that have not started (after one already being sent), and no later update repeats the urgent mark.
- **Every window counts:** application-wide activation covers every window of the application, including ones opened after the request. GPUI at the pin has no hook for every new window, so while an application-wide request is active (at most its time limit) YARD looks for new windows every 16 ms; a window that gains and loses focus within one such interval can be missed (`TODO(dock-attention-window-hook)`: an all-window activation hook in GPUI).
- **Nothing left behind on Linux:** once an urgent mark may have reached a launcher, YARD owes it a clear, even if the call then failed; every launcher that may hold it (by its unique bus name, the old one too after an owner change) is cleared when the request ends or the application quits.
- Elsewhere on Wayland it is unavailable.

## Lifetime

- Everything is kept in memory: a new start begins clear, and nothing is saved.
- Quit clears the badge, progress, and attention before the connection to the system closes; writes after quit has started are refused.
- The badge is not announced by itself: an application that shows a count says it in its own window (as `Badge::count` does).

## Logging

| Group | When |
|---|---|
| `dock-badge-set{extension, backend, clear}` | a badge is set or cleared; it ends with a `debug` line carrying `result` |
| `taskbar-progress-set{extension, backend, mode}` | progress is set; it ends with a `debug` line carrying `result` |
| `dock-attention{extension, backend, operation}` | attention is requested or cancelled |
| `dock-taskbar-clear{backend, reason}` | everything is cleared on quit (`reason = quit`); it ends with a `debug` line carrying `result`. An owner clearing its slot is logged by that slot's group (`clear`) |

Expected refusals are an `info` with a fixed reason; a recovered failure is one `WARN` per kind. No count, percentage, window title or handle, path, native error text, or D-Bus payload appears in any line; the public and adapter types print without them (`Debug` is redacted); the Dock animation never logs above `trace`.

## Tests

- **Handle,** with a recording backend and a fake clock: clear, 1, 99, 100, 120, the maximum; both slots and their owners; each progress state and invalid percentages; refusals and failures keeping the last state; several windows and none; stale requests; shutdown.
- **Adapters,** with fakes below them: the macOS label, the tile view and its redraw, cancelling by request id; Windows progress calls, the overlay and its cleanup, the taskbar button created late or twice, a destroyed window, an Explorer restart; X11 atoms; Linux's message and its properties, the launcher appearing and leaving, a missing desktop file, ordered writes, and the clear on quit; no attention route ever activates a window.
- **Lifetime:** the first window and none, closing the card or the window, quit, a close racing a delayed request, and nothing written to settings or the session.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/dock_taskbar_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Dock and taskbar** tab, opened from the Tours list or with **Tours: Open Dock and taskbar**; it does nothing until the tab is first selected, and `DOCK_TASKBAR_TOUR=<case>` opens the tab on that case at startup. It changes no system setting; all it sets is cleared when the card closes and on quit.

| Case | What it shows |
|---|---|
| `badge` | Buttons for 0, 1, and 120: the badge, `99+` on macOS and Windows, the full count in the card's status line. |
| `progress` | Buttons for none, indeterminate, 40 %, error, and paused; unavailable states on Linux say so. |
| `attention` | "Request attention in 3 seconds": switch to another application before it fires; a second press says it is already active; returning to YARD ends it. |

## Stages

Done. `yard_shell/dock_taskbar` (the handle, the slots, attention, and the native adapters) was written in `src/dev/` and promoted (`8d6f590`). Production startup installs the native backend (the memory one under tests) and `TestApp` the memory one; while under review only the review entry point installed it. The production parts it changed were stamped after review: `yard_app/startup` (installing the backend), `yard_test/harness` (the fake), and `yard_shell`'s `Cargo.toml` features (no new package: more features of `objc2-app-kit` and `windows`, and the already locked `raw-window-handle`, `x11rb`, and `zbus` 5).

## Parts

- **A:** the badge and progress, with the native adapters.
- **B:** attention.
- **C:** the tour.

## Not in this slice

- Critical or repeating attention, flashing a Wayland surface without a launcher, and a fallback through the tray or notifications.
- Adding up several extensions' counts, showing background jobs on the icon by itself, badge text other than a count, and changing the icon.
- Docks other than those that own the `LauncherEntry` name (such as Plank alone), and saving any of it.
