# System events tour

This tour exercises `system-events` (#71): the state and events (part A) and keep-awake (part B).

In `cargo run -p yard dev` it is the **System events** tab: open it from the Tours list, or with **Tours: Open System events** in the command palette. It does nothing until its tab is first selected. `SYSTEM_EVENTS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "System events". An unknown case logs a `WARN` and draws nothing.

It changes no system setting, never puts the computer to sleep, and probes no server. Its only native action is a keep-awake held while its switch is on: off at start, released when switched off, when the card closes, and on quit.

## Running it

```sh
SYSTEM_EVENTS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `observe` | Look at the card. Then, if you can: unplug or plug the power, turn Low Power Mode (macOS) or battery saver (Windows) or power saver (Linux) on and off, turn Wi-Fi off and on, connect or disconnect a display, and put the computer to sleep yourself and wake it. | The card shows the power source, power saver, and network, each as a value, "waiting", or "unavailable", and whether sleep and display events can be observed here. Each change appears in the list of recent events (newest first, at most ten) within a second or two; after a wake the fields are read again. `system-events-start{backend}` reads each field; `system-event{kind}` only for real changes; no network or display name in any line. |
| `keep-awake` | Turn **Keep awake** on, then off; turn it on again and close the card; turn it on again and quit. On macOS check Activity Monitor's "Preventing Sleep" column (or `pmset -g assertions`); on Windows `powercfg /requests`; on Linux the session's inhibitors. | The switch shows asking, then held (or unavailable). While held, the system lists the application as preventing idle sleep with the tour's reason; switching off, closing the card, and quitting each remove it. `system-keep-awake-request{extension}` ends with `result`; `system-keep-awake-release{extension}` per release; the reason text appears in no line. |
