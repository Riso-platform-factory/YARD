# Dock and taskbar tour

This tour exercises `dock-taskbar` (#72): the badge and progress (part A) and attention (part B).

In `cargo run -p yard dev` it is the **Dock and taskbar** tab: open it from the Tours list, or with **Tours: Open Dock and taskbar** in the command palette. It does nothing until its tab is first selected. `DOCK_TASKBAR_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Dock and taskbar". An unknown case logs a `WARN` and draws nothing.

It changes no system setting. Everything it sets is cleared when the card closes and on quit.

## Running it

```sh
DOCK_TASKBAR_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

On Linux the badge and progress need a launcher that understands `LauncherEntry` (KDE Plasma, Ubuntu Dock, Dash to Dock) and the application's desktop file installed; without them the card says unavailable.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `badge` | Press "0", "1", and "120". Then close the card. | The Dock icon (macOS) or taskbar button (Windows) shows no badge, `1`, then `99+`; on Linux the launcher shows the count its own way. The card's status line says the full count and the result. Closing the card clears the badge. `dock-badge-set` ends with `result`; no count in any line. |
| `progress` | Press "None", "Indeterminate", "40 %", "Error", "Paused". Turn on reduced motion (macOS: Accessibility → Display) during Indeterminate. Then close the card. | The Dock tile or taskbar button shows nothing, a moving segment (still under reduced motion), 40 %, an error look, a paused look. On Linux, Indeterminate, Error, and Paused say unavailable. Closing the card clears it. `taskbar-progress-set` with `mode`; no percentage in any line. |
| `attention` | Press "Request attention in 3 seconds", then switch to another application before it fires. Press it again while it is active. Return to YARD. | The Dock icon bounces once (macOS), the taskbar button flashes a few times (Windows), or the window list marks it (X11, Wayland with a launcher). The second press says it is already active. Returning to YARD ends it. The window is never raised or focused by it. `dock-attention` with `operation`; no window title in any line. |
