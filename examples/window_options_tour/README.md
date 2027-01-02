# Window options tour

This tour exercises `window-options` (#68): window sizes (part A), a title per window (part B), full screen (part C), and always on top (part D).

In `cargo run -p yard dev` it is the **Window options** tab: open it from the Tours list, or with **Tours: Open Window options** in the command palette. It does nothing until its tab is first selected. `WINDOW_OPTIONS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Window options". An unknown case logs a `WARN` and draws nothing.

It changes no system setting, display, or window manager rule. Its windows are YARD windows that close with the application.

## Running it

```sh
WINDOW_OPTIONS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

Use a fresh home each run, so no saved placement changes what a window opens with.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `sizes` | Press "Open a small window" (opens at 480 × 320, minimum 360 × 240) and "Open a large window" (opens at 3000 × 2000, minimum 400 × 300). Drag each window's corner down as far as it goes. | The small window opens at 480 × 320. The large one is fitted to the visible area of its display, with a `WARN` that gives the reason. Neither can be made smaller than its minimum. Each `window-open` group has one `debug` line with `source = window` and the size. The application's own first window has `source = default`. |
| `fullscreen` | Press "Enter full screen", then leave it with the key (`ctrl-cmd-f` on macOS, `f11` on Windows and Linux). Then use View → Enter Full Screen (macOS: AppKit's own View item). Quit while full screen and run again with the same `YARD_HOME`. | The window goes to the system's own full screen (on macOS its own Space) and back to the size it had before. On Windows and Linux the View item reads Exit Full Screen while full screen. Pressing the key twice quickly changes it once. After the restart it reopens full screen, and leaving it gives back the earlier size. `window-fullscreen` groups end with `result` `entered` or `exited`. |
| `topmost` | Press "Open a second window". In one window press "Toggle always on top", then open Window → Always on Top in each window. | The card shows the state as on, off, or unavailable. The window that is on stays above the other application windows. The menu item is checked only in the window that is on, and follows the active window (on macOS too, in the native menu). On Wayland, and on X11 without support, the item is disabled and the card says unavailable. `window-always-on-top` groups end with `result`. Nothing about it is saved: a restart opens without it. |
| `titles` | Press "Open a titled window" (title "Tour: Notes"), "Rename" (to "Tour: Draft"), "Blank title", and "Reset". | The second window's title bar shows its own title, then the new one; a blank title and Reset show the application's title. The first window keeps the application's title throughout. A screen reader (VoiceOver, Narrator, Orca) reads the same title as the title bar. No title appears in any log line; `window-title-set` groups carry only `window` and `own`. |

On Linux, with any case: open Settings → Appearance and change **Window frame** to "Drawn by the system", then back. Every open window changes at once: the system's frame appears and YARD's corners, shadow, and window buttons go, then the reverse. Where the desktop has no frame of its own (GNOME on Wayland) nothing changes on screen. Each change logs one `window-decorations` group with the number of windows. macOS and Windows do not have the setting.
