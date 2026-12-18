# global-shortcuts: system-wide shortcuts through the handle

<p><img src="../images/tours/global_shortcuts_tour.gif" alt="Global shortcuts tour: Register and release the shortcut with the memory service" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Global shortcuts</b>: Register and release the shortcut with the memory service. In a native run the system delivers this shortcut even while another application is focused.</sub></p>

A quick-capture or clipboard application opens with a key the user presses anywhere, even when another application has focus. YARD's key bindings work only in its own windows, and GPUI has no system-wide shortcut. `global-shortcuts` lets an extension register one through the handle, on macOS, Windows, and X11.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: keystroke parsing and the keymap's chord spelling; no global hotkey (Apache-2.0);
- YARD's `yard_keymap` (the chord spelling), settings sections and their observers, the tray's deferred dispatch of native events, app lifecycle (keep-alive), and system-events (a token released on drop);
- `global-hotkey` 0.11 (Apache-2.0 OR MIT), `x11rb` and `xkeysym` (already locked), the XDG `GlobalShortcuts` portal; macOS `RegisterEventHotKey`, Windows `RegisterHotKey`, X11 `XGrabKey`; Electron `globalShortcut`, the Tauri plugin, Qt.

## Systems

- **macOS:** `global-hotkey` 0.11 (a new dependency, Apache-2.0 OR MIT, with `keyboard-types` and `crossbeam-channel`, MIT OR Apache-2.0), its manager owned by the main thread, which also makes every release (Carbon's calls are not thread-safe). It needs no Accessibility or Input Monitoring permission.
- **Windows:** YARD's own `RegisterHotKey` on a hidden message-only window, through the `windows` bindings `yard_shell` already uses, since `global-hotkey` cannot report whether destroying its window released what it held. `global-hotkey` is only a test dependency there, to check that both map keys the same way.
- **X11:** YARD's own checked key grabs with `x11rb` on a private connection, including the Caps Lock and Num Lock variants, all rolled back if one fails. The modifiers are the server's own: Alt, Super, and Num Lock are read from its modifier map, never assumed to be `Mod1`, `Mod4`, and `Mod2`. The worker blocks on the connection and a wake signal, never polling on a timer. Releasing or rolling back a registration while its key is held also ends the keyboard grab that press started, so no other application loses keys. If the connection is lost, every registration on it ends at once (callbacks retired, queued presses dropped), and later requests are `Unavailable` (no service), never `AlreadyRegistered` against a dead entry. (`global-hotkey`'s X11 worker can report success after failing, so YARD does not use it there.) `ctrl-alt-F1` to `ctrl-alt-F11` without Shift are the X server's own switch-VT keys (F12 is not a valid chord): the server takes the press before any grab, so YARD refuses such a registration on X11 as `Conflict` rather than granting a shortcut that never fires; with Shift (`ctrl-alt-shift-f9`) it works.
- **Choosing the system on Linux:** a session whose type is `x11` with a reachable `DISPLAY` is X11; with no session type, a `DISPLAY` and no `WAYLAND_DISPLAY` is X11 too (a bare X server or Xvfb). Any other or unknown session, or an unreachable server, is unavailable with its reason.
- **Wayland,** and a mixed session even with XWayland: the XDG `GlobalShortcuts` portal (below, [YARD#62](https://github.com/Riso-platform-factory/YARD/issues/62)). Without the portal: unavailable (`Unavailable(Wayland)`).

## The handle

- `ext.register_global_shortcut(cx, id, chord, callback)` returns, asynchronously, a registration or an error; dropping the registration releases the shortcut, and `close()` reports a release failure. Success means the system confirmed it.
- **Chords:** YARD's spelling (`ctrl-alt-shift-f9`): one chord, at least one modifier other than Shift, a letter, a digit, or F1–F11. Sequences, punctuation, media keys, and modifier-only chords are refused. Tokens are case-insensitive (`CTRL-ALT-K` is `ctrl-alt-k`); Shift is only ever an explicit `shift`. A chord the backend cannot take is refused before any other check (`DuplicateId`, `AlreadyRegistered`) and uses no native id. On Windows the Windows key (`win`, also spelled `cmd` or `super`) is refused as `InvalidChord`, since Win32 reserves its shortcuts for the system; on macOS it is `cmd`, on X11 `super`. The key is matched by its position on a US layout; following keyboard layout changes waits.
- **Errors:** `InvalidChord`, `DuplicateId`, `AlreadyRegistered` (this application), `Conflict` (another application holds it), `Unavailable(reason)`, and `Failed`. There is no per-extension count limit; running out of native ids is `Failed`.
- **No defaults:** YARD registers nothing by itself. An extension keeps the user's choice in its own settings section (for example `"global_shortcut": "ctrl-alt-shift-f9"`, `null` to turn it off) and re-registers when it changes: the old one is released first, and a refused change leaves none active.
- **Release always finishes:** a failed native release is the backend's to retry: every way a registration ends (drop, `close()`, a change, quit, a grant that arrives after the request was dropped or after quit) leaves the shortcut either released or queued for another attempt, and quit drains the queue, failures it causes included; on Windows a release still refused when the drain ends is released by destroying the hidden window that owns it, a failure of which is one `WARN`. The callback is retired at once either way, and `close()` still reports the first failure. One exception: on macOS `global-hotkey` 0.11 drops its Carbon handle when the system refuses a release, so that release cannot be tried again; the callback is still retired, `close()` reports `Failed`, one `WARN` is logged, and the chord stays held by this process until it exits (`TODO(global-shortcuts-carbon-retry)`, unblocked by an upstream fix).
- **Never blocking the UI thread:** dropping, closing, changing, and quitting never wait on native I/O on the UI thread; `close()` is a task that completes with the release's result; quit gives native work a bounded time and never joins a stalled worker without limit.
- **Quit wins:** the service observes quit before any extension's quit observer runs (it is installed at startup, before extensions); a request first polled after quit started is `Unavailable` (shutting down), even if it was refused or confirmed before.
- **Delivery:** the native event only queues the registration's id; the callback runs on the UI thread, once per press (holding the key does not repeat; holding one shortcut never blocks another's press, and a missed key release never stops later presses), only while the registration is current. A press after release or quit is dropped.
- **No window:** it works without a window only while the application keeps running (its keep-alive); opening a window is the extension's choice (`yard_shell::reopen` or an action).

## Wayland through the portal

The desktop, not YARD, owns a Wayland shortcut: the portal asks the user to accept it, and the user may pick another key or none.

- **When:**
  - The portal backend is used in a Wayland session, or a mixed session, when the session bus has `org.freedesktop.portal.Desktop` with the `GlobalShortcuts` interface at version 1 or later.
  - YARD probes this once, off the UI thread, with a deadline.
  - When the portal is missing, the bus cannot be reached, or the version is too old, a request is `Unavailable(Wayland)`, as it is today.
- **Library:**
  - `ashpd`'s `global_shortcuts` feature. `ashpd` 0.13.13 and `zbus` are already locked, so this adds no new crate.
  - On a host install (not Flatpak), the application identifies itself with its product identifier through the portal's host app registry when the portal offers it. This lets the desktop show the product's name in its consent dialog.
- **One portal session per registration:**
  - A registration calls `CreateSession`, then `BindShortcuts` with one shortcut.
  - **The shortcut's id** is `<extension>.<id>`. It is stable across runs, so the desktop remembers the user's choice.
  - **Its description** is the extension's catalog string `<extension>.global_shortcut.<id>`, falling back to the id.
  - **Its preferred trigger** is the chord in the XDG shortcut spelling: `CTRL`, `ALT`, `SHIFT`, `LOGO`, then the key's keysym name. For example `ctrl-alt-shift-f9` becomes `CTRL+ALT+SHIFT+F9`. Chord parsing and its refusals are the same as on other systems and come first.
- **Result:**
  - **Success** means the portal answered `0` and its list holds the shortcut's id. The registration then reports the trigger the desktop assigned (`GlobalShortcutRegistration::assigned_trigger() -> Option<SharedString>`, the portal's own description, possibly not the requested chord, possibly empty). On other systems it returns `None`.
  - **The user declining** (response `1`) is `Unavailable(Declined)`, a new reason.
  - **Response `2`,** or a transport failure, is `Failed` with one `WARN`.
  - `CreateSession` and the capability probe have deadlines. The consent dialog does not, since the user may take time. Dropping the request or quitting closes its portal `Request` and session, and a grant that arrives after that is closed at once.
- **Delivery:**
  - An `Activated` signal for the registration's session and id queues one press.
  - An `Activated` repeated before its `Deactivated` is a key repeat and is dropped.
  - Signals for another session or id are ignored.
  - The callback rules are those of the other systems: on the UI thread, once per press, only while the registration is current.
- **Release:**
  - Drop, `close()`, a change, and quit close the registration's portal session (`Session.Close`), off the UI thread.
  - When the desktop closes the session itself (the user revoked it, or the portal restarted), the registration ends: its callback is retired, queued presses are dropped, and it is logged with cause `revoked`. `close()` afterwards is `Ok`.
  - Quit closes every portal session within the bounded quit time, as on the other systems.
- **Conflict:** the portal reports no conflict with another application. The desktop resolves it in its dialog, so `Conflict` does not occur on Wayland.

## Logging

| Group | When |
|---|---|
| `global-shortcut-register{extension, backend}` | a shortcut is registered; it ends with a `debug` line carrying `result`; refusals are an `info` |
| `global-shortcut-unregister{extension, backend, cause}` | it is released: `drop` (also when an extension drops the old one to change it), `close`, `quit`, or `revoked` (the desktop closed a portal session) |

Native work for a registration (the X11 worker's grabs and rollback included) runs inside its group. A request dropped before the system granted it opens no `global-shortcut-unregister` group; a grant that arrives later is released inside one. A press logs at `trace` with fixed fields. `backend` is `macos`, `windows`, `x11`, or `portal`. No chord, id chosen by the extension, label, assigned trigger, portal session or request path, native error text, window, or other application appears in any line.

## Tests

- **Handle,** with an in-memory native seam: chord parsing and refusals, two extensions apart, each error, one callback per press in order, releases and stale presses dropped, register-drop-register races, a callback that registers or drops, release on quit.
- **Adapters:** platform selection (Wayland with `DISPLAY` set, an unknown session, no service) without changing the process environment; key and status mapping; on Xvfb, a checked grab, a conflict from a second connection, a press through XTEST, the lock variants, a lost connection, and taking a released chord; letters and digits as well as F-keys; a held key not repeating; two shortcuts held overlapping; presses with Caps Lock and Num Lock on; rollback when the last variant fails; a non-default modifier map; release while the key is held; cancelling a request in flight; quit ungrabbing and stopping the worker. The Windows and macOS key tables are checked entry by entry; consecutive release failures, also first met at quit.
- **Portal,** against a fake `GlobalShortcuts` portal on a private `dbus-daemon` (the pattern of `system_events_linux_dbus.rs`; required on the runner with `YARD_REQUIRE_DBUS=1`):
  - backend selection: Wayland with the portal gives `portal`; without it, or with version 0, `Unavailable(Wayland)`;
  - grant: the preferred trigger is sent in XDG spelling, and the assigned trigger is reported;
  - decline is `Unavailable(Declined)`, and response 2 is `Failed`;
  - a `CreateSession` that never answers ends at its deadline;
  - a request dropped while the dialog is open closes its request and session, and a late grant is closed;
  - one press per `Activated`, repeats dropped, and another session's signals ignored;
  - drop, `close()`, and quit each close the session (the fake records `Close`), and a session closed by the fake is `revoked`;
  - two registrations have two sessions.
- **Settings:** an extension's field changed, a bad chord, a conflict, removal, a disabled extension, no window with keep-alive.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/global_shortcuts_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Global shortcuts** tab, opened from the Tours list or with **Tours: Open Global shortcuts**; it does nothing until the tab is first selected, and `GLOBAL_SHORTCUTS_TOUR=<case>` opens the tab on that case at startup. It registers a shortcut only when the person presses **Register**, only one of `ctrl-alt-shift-f8`, `-f9`, or `-f10`, and releases it when another is chosen, the card closes, or the application quits.

| Case | What it shows |
|---|---|
| `active` | Register, switch to another application, press it twice and hold it once: three presses counted; choose another and the first is released. |
| `conflict` | Two tour instances with separate homes: the second sees the conflict; release in the first and retry. |
| `unavailable` | In a Wayland session without the `GlobalShortcuts` portal: unavailable, and no presses. |
| `portal` | In a Wayland session with the portal: **Register** shows the desktop's consent dialog; after accepting, pressing the trigger the desktop assigned counts; declining shows unavailable with the reason "Declined". Checked by a person on a Wayland desktop; the runner checks the fake portal. |

## Stages

Done. `yard_shell/global_shortcuts` is production (promoted `dc2e862`): the handle, the registry, the memory fake, and the logging (part A, `a85fe0e`), and the macOS, Windows, and X11 adapters with startup (part B, `fb6b1fc`). Production parts changed and stamped after review: `yard_app/startup` (installing the service), `yard_test/harness` (the fake), and `yard_shell`'s `Cargo.toml` (`global-hotkey` on macOS, and as a test dependency on Windows; `x11rb` and `xkeysym` on Linux). The tour is `11ca088` and stays in `app/yard/src/dev/review.rs`. The Wayland portal backend (YARD#62) is part of `yard_shell/global_shortcuts`; its suites run against a fake portal on a private `dbus-daemon` on the Linux runner, and a real desktop's consent dialog is checked by a person. The X11 suites run only on Linux with Xvfb, and presses from another application are checked by a person (YARD-testing).

## Parts

- **A:** chords, registrations, delivery, and logging, with the fake.
- **B:** the native adapters and startup.
- **C:** the tour.

## Not in this slice

- Changing a Wayland trigger from YARD (the desktop's settings own it, through `ConfigureShortcuts`), media keys, sequences, following keyboard layout changes, and a shared shortcut editor or global entries in `keymap.json`.
- Default shortcuts, starting the application from a shortcut, and changing the desktop's own shortcuts.
