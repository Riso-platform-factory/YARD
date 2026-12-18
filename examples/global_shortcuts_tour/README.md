# Global shortcuts tour

This tour exercises `global-shortcuts` (#77): an extension registering a system-wide shortcut through the handle, receiving its presses while another application has focus, and releasing it.

In `cargo run -p yard dev` it is the **Global shortcuts** tab: open it from the Tours list, or with **Tours: Open Global shortcuts** in the command palette. It does nothing until its tab is first selected. `GLOBAL_SHORTCUTS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Global shortcuts". An unknown case logs a `WARN` and draws nothing.

It registers nothing until you press **Register**, and only one of three fixed chords: `ctrl-alt-shift-f8`, `ctrl-alt-shift-f9`, or `ctrl-alt-shift-f10`. It releases the shortcut when you choose another chord, press **Release**, close the card's window, or quit. It never changes the desktop's own shortcuts.

## Running it

```sh
GLOBAL_SHORTCUTS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `active` | Choose `ctrl-alt-shift-f9` and press **Register**. Switch to another application and press the chord twice, then hold it for a second. Come back, choose `ctrl-alt-shift-f10` (the first is released, the second registered), and press the old chord once. Press **Release**. | The status reads "Registered" once the system confirms it. The press counter reads 3 after two presses and one hold (holding does not repeat). After the change the old chord no longer counts. After **Release** the status reads "Not registered" and no chord counts. `global-shortcut-register{extension, backend}` ends with `result`; `global-shortcut-unregister{…, cause=drop}` for the change and `cause=close` for **Release**; presses at `trace`. No chord in any line. |
| `conflict` | Run the tour twice with two different `YARD_HOME` folders. Register `ctrl-alt-shift-f9` in the first, then in the second. Press **Release** in the first and **Register** again in the second. | The second shows "Taken by another application" (`Conflict`) and counts nothing; after the first releases, the second's retry shows "Registered" and counts presses. The refusal is an `info` with a fixed reason. |
| `unavailable` | Run it in a Wayland session whose desktop has no `GlobalShortcuts` portal (or any session the contract lists as unavailable) and press **Register**. | The status reads "Unavailable" with the reason ("Wayland session", "No service", …); no presses count; the **Register** button stays usable for a retry. |
| `portal` | Run it in a Wayland session whose desktop has the `GlobalShortcuts` portal (GNOME, KDE) and press **Register**. | The desktop asks for consent. Accept: pressing the trigger the desktop assigned counts presses. Decline: the status reads "Unavailable" with the reason "Declined". |

On every case, quitting with a shortcut registered releases it (`cause=quit`).
