# system-events: sleep and wake, power, displays, network, and keep-awake

<p><img src="../images/tours/system_events_tour.gif" alt="System events: Acquire and release an in-memory keep-awake request." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>System events</b>: Acquire and release an in-memory keep-awake request.</sub></p>

An application pauses a sync before the computer sleeps and checks again when it wakes, uses less power on battery or in power saver, notices a display added or removed, shows that it is offline, and keeps the computer awake during a long export. GPUI reports sleep, wake, displays, and keep-awake, but an extension cannot reach them, and power source and network have no API at all. `system-events` adds them to the extension handle.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `on_system_sleep`, `on_system_wake`, `prevent_idle_sleep` and its `ActivityGuard`, `observe_displays`, `power_mode` (Apache-2.0);
- Zed's agent thread holding a guard while a turn runs and its updater restarting work on wake, as design only (GPL);
- YARD's autostart (a native service with a memory backend for tests), notifications, accessibility preferences, app lifecycle, and background jobs;
- native sources: IOKit power sources, `NSProcessInfo` low power mode, `nw_path_monitor` (macOS); `GetSystemPowerStatus`, power setting notifications, `INetworkListManager` (Windows); logind, UPower, power-profiles-daemon, NetworkManager, the Inhibit portal (Linux); Electron `powerMonitor` and `powerSaveBlocker`, Qt `QNetworkInformation`.

## The handle

- `ext.system_state(cx)` returns the current `SystemState`; `ext.observe_system_events(cx, handler)` returns a subscription that ends when dropped; handlers run on the UI thread.
- **Each field is `Pending`, `Available(value)`, or `Unavailable`:** pending until the first reading, unavailable when the system, a missing service, or a failure gives no answer. An unavailable field never shows a stale value.
  - **Power source:** external, battery, UPS, battery or UPS (Windows without a subtype), or "not on battery" (Linux's UPower says only that).
  - **Power saver:** on or off.
  - **Network:** `Online`, `Limited`, or `Offline`, as the system reports it (macOS: a usable path; Windows and Linux: the system's internet check). It is a hint: YARD never probes a server, and an extension never refuses to try a request because of it.
  - **Sleep and display events:** whether they can be observed here.
- **Events:** `WillSleep`, `DidWake`, a display added, removed, or changed (bounds or refresh rate), and a field that changed. YARD subscribes before the first reading, merges bursts, applies a change to the state before telling handlers, and never makes up a sleep and wake pair. After a wake it reads every field again. A sleep handler must be short (the system gives little time).
- **Sleep is delivered in time:** `WillSleep` handlers run inside the system's sleep callback (GPUI's, on the UI thread), before it returns; on Linux as soon as logind's signal arrives. A sleep or wake from a source that went away and came back is judged afresh, so a missed `WillSleep` never hides the next real `DidWake`.
- **A field is only as good as its subscription:** a field whose native registration failed is `Unavailable`, never its first snapshot frozen; YARD retries the registration off the UI thread every 60 seconds and reads the field when it succeeds. Each native call has a time limit (5 seconds), and one slow service never holds another field or the sleep signals back (on Linux: signals matched by provider, drained while calls are pending).
- **Windows power source:** the detailed subtype (battery or UPS) from the power setting wins over the coarse status while it is fresh; a wake refreshes it; `BatteryOrUps` only when no subtype can be had. A missing battery alone is not proof of a UPS.
- **NetworkManager:** `Online` only in its global-connectivity state, unless its check says otherwise; local, site, connecting, and disconnecting are `Limited`; disconnected and asleep are `Offline`.
- **Quit** stops every native observer and releases its registrations within GPUI's shutdown time; no handler runs after.
- **Where it comes from:** GPUI's sleep and wake on macOS and Windows, logind's `PrepareForSleep` on Linux; GPUI's display events on macOS, Windows, and Wayland (unavailable on X11, where GPUI does not follow monitors); native adapters for power source, saver, and network. No new package: `zbus` (already locked) on Linux, more features of `windows` on Windows, and `objc2`-family crates already locked on macOS.

## Keep-awake

- `ext.prevent_idle_sleep(reason, cx)` returns, asynchronously, a `KeepAwake` token or an error (`InvalidReason`, `Unavailable`). A reason is not blank, has no control character, and is at most 256 bytes. Through GPUI on Linux a missing portal, a refusal, and a timeout all read as `Unavailable` (GPUI does not tell them apart); after committed quit every request is `Unavailable`. The reason is a short sentence in the user's language; the system may show it (Activity Monitor, `powercfg /requests`, the Linux portal).
- The token keeps the computer from sleeping when idle until it is dropped; several tokens are independent. A token that arrives after its owner gave up is released at once.
- It does not keep the display on, and it cannot stop a sleep the user asks for, a closed lid, or a low battery. On Linux it needs an Inhibit portal; without one it is unavailable.
- Committed quit releases every token, and a token not yet handed over when quit commits is never handed over. On Linux, GPUI asks the portal to release without waiting for its answer; the portal also releases what a client held when the client goes away, so nothing outlives the process (`TODO(system-events-portal-release)`: an awaited release, unblocked by GPUI returning the portal's close). When a native release fails, GPUI logs the native error itself, outside YARD's redaction (`TODO(system-events-gpui-release-log)`: unblocked by GPUI reporting it to the caller instead).

## Logging

| Group | When |
|---|---|
| `system-events-start{backend}` | the service starts and reads each field; an unavailable field is one `WARN` per episode in the diagnostic log |
| `system-event{kind}` | a real change, with only fixed values (`kind`, the new value, display change flags) |
| `system-keep-awake-request{extension}` | a keep-awake is asked for; it ends with a `debug` line carrying `result` |
| `system-keep-awake-release{extension}` | a token is released |

No reason text, display name, serial, UUID, network name, address, interface, URL, machine id, or native error appears in any line. The public types print without native details (`Debug` is redacted).

## Tests

- **State and events,** through a fake native seam and the real handle: first readings, each field unavailable on its own, loss and recovery of a service, reading again after wake, duplicate and spurious signals, displays added, removed, and changed, a handler that subscribes or drops inside a callback, nothing after the subscription is dropped. The native parsers (Windows flags and payloads, macOS path status, NetworkManager and UPower values) with known and invalid inputs; a private test D-Bus daemon for Linux ordering (a signal before the first reading completes) and a service replaced by a new owner; with `YARD_REQUIRE_DBUS=1` (the Linux runner) a missing daemon fails these tests instead of skipping them.
- **Keep-awake:** two tokens, release on drop and on quit, drop while the request is pending, a late grant released once, a refused request, nothing after teardown.
- **Startup:** the service installed before extensions, a fake in `TestApp`, no test touching the host, production-only startup unchanged.
- **Logging,** in a file of its own, run 20 times, with planted reasons and network and display names that must not appear.

### The test extension

`examples/system_events_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **System events** tab, opened from the Tours list or with **Tours: Open System events**; it does nothing until the tab is first selected, and `SYSTEM_EVENTS_TOUR=<case>` opens the tab on that case at startup. It changes no system setting, never puts the computer to sleep, and probes no server; its only native action is a keep-awake held while the card is open, off at start, released when switched off, when the card closes, and on quit.

| Case | What it shows |
|---|---|
| `observe` | The current power source, saver, and network, whether sleep and display events can be observed, and a short list of recent events (plug or unplug, sleep and wake, a network change, a display connected by the reviewer). |
| `keep-awake` | A **Keep awake** switch with its state (asking, held, unavailable); switching off, closing the card, and quitting release it. |

## Stages

Done. `yard_shell/system_events` (the handle, the state, the native adapters, and the keep-awake token) was written in `src/dev/` and promoted (`1ca6a1d`); production startup installs the system backend and `TestApp` the memory one. The production parts it changed were stamped after review: `yard_app/startup` (installing the service), `yard_test/harness` (the fake), and `yard_shell`'s `Cargo.toml` (features of crates already locked).

## Parts

- **A:** the state and events, with the native adapters.
- **B:** keep-awake.
- **C:** the tour.

## Not in this slice

- Thermal state, battery charge and health, power plans, lock and unlock, shutdown, delaying sleep, and keeping the display on.
- Monitor events on X11, network status without NetworkManager on Linux, probing a server, and captive portals.
- Changing the HTTP or WebSocket clients' behaviour, and keeping a history of events.
