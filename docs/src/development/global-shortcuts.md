# global-shortcuts: system-wide shortcuts through the handle

A quick-capture or clipboard application opens with a key the user presses anywhere, even when another application has focus. YARD's key bindings work only in its own windows, and GPUI has no system-wide shortcut. `global-shortcuts` lets an extension register one through the handle, on macOS, Windows, and X11.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: keystroke parsing and the keymap's chord spelling; no global hotkey (Apache-2.0);
- YARD's `yard_keymap` (the chord spelling), settings sections and their observers, the tray's deferred dispatch of native events, app lifecycle (keep-alive), and system-events (a token released on drop);
- `global-hotkey` 0.11 (Apache-2.0 OR MIT), `x11rb` and `xkeysym` (already locked), the XDG `GlobalShortcuts` portal; macOS `RegisterEventHotKey`, Windows `RegisterHotKey`, X11 `XGrabKey`; Electron `globalShortcut`, the Tauri plugin, Qt.

## Systems

- **macOS and Windows:** `global-hotkey` (a new dependency, Apache-2.0 OR MIT, with `keyboard-types`, `crossbeam-channel`, and `windows-sys`, all MIT OR Apache-2.0). On macOS it needs no Accessibility or Input Monitoring permission.
- **X11:** YARD's own checked key grabs with `x11rb` on a private connection, including the Caps Lock and Num Lock variants, all rolled back if one fails. (`global-hotkey`'s X11 worker can report success after failing, so YARD does not use it there.)
- **Wayland,** and a mixed session even with XWayland: unavailable. The `GlobalShortcuts` portal needs per-desktop consent and identity and waits for a later slice (`TODO(global-shortcuts-wayland)`).

## The handle

- `ext.register_global_shortcut(cx, id, chord, callback)` returns, asynchronously, a registration or an error; dropping the registration releases the shortcut, and `close()` reports a release failure. Success means the system confirmed it.
- **Chords:** YARD's spelling (`ctrl-alt-shift-f9`): one chord, at least one modifier other than Shift, a letter, a digit, or F1–F11. Sequences, punctuation, media keys, and modifier-only chords are refused. Tokens are case-insensitive (`CTRL-ALT-K` is `ctrl-alt-k`); Shift is only ever an explicit `shift`. The key is matched by its position on a US layout; following keyboard layout changes waits.
- **Errors:** `InvalidChord`, `DuplicateId`, `AlreadyRegistered` (this application), `Conflict` (another application holds it), `Unavailable(reason)`, and `Failed`. There is no per-extension count limit; running out of native ids is `Failed`.
- **No defaults:** YARD registers nothing by itself. An extension keeps the user's choice in its own settings section (for example `"global_shortcut": "ctrl-alt-shift-f9"`, `null` to turn it off) and re-registers when it changes: the old one is released first, and a refused change leaves none active.
- **Release always finishes:** a failed native release is the backend's to retry: every way a registration ends (drop, `close()`, a change, quit, a grant that arrives after the request was dropped or after quit) leaves the shortcut either released or queued for another attempt, and quit drains the queue, failures it causes included. The callback is retired at once either way, and `close()` still reports the first failure.
- **Quit wins:** a request first polled after quit started is `Unavailable` (shutting down), even if it was refused or confirmed before.
- **Delivery:** the native event only queues the registration's id; the callback runs on the UI thread, once per press (holding the key does not repeat), only while the registration is current. A press after release or quit is dropped.
- **No window:** it works without a window only while the application keeps running (its keep-alive); opening a window is the extension's choice (`yard_shell::reopen` or an action).

## Logging

| Group | When |
|---|---|
| `global-shortcut-register{extension, backend}` | a shortcut is registered; it ends with a `debug` line carrying `result`; refusals are an `info` |
| `global-shortcut-unregister{extension, backend, cause}` | it is released: `drop` (also when an extension drops the old one to change it), `close`, or `quit` |

A press logs at `trace` with fixed fields. No chord, id chosen by the extension, label, native error text, window, or other application appears in any line.

## Tests

- **Handle,** with an in-memory native seam: chord parsing and refusals, two extensions apart, each error, one callback per press in order, releases and stale presses dropped, register-drop-register races, a callback that registers or drops, release on quit.
- **Adapters:** platform selection (Wayland with `DISPLAY` set, an unknown session, no service) without changing the process environment; key and status mapping; on Xvfb, a checked grab, a conflict from a second connection, a press through XTEST, the lock variants, a lost connection, and taking a released chord.
- **Settings:** an extension's field changed, a bad chord, a conflict, removal, a disabled extension, no window with keep-alive.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/global_shortcuts_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. Without `GLOBAL_SHORTCUTS_TOUR` it does nothing. It registers a shortcut only when the person presses **Register**, only one of `ctrl-alt-shift-f8`, `-f9`, or `-f10`, and releases it when another is chosen, the card closes, or the application quits.

| Case | What it shows |
|---|---|
| `active` | Register, switch to another application, press it twice and hold it once: three presses counted; choose another and the first is released. |
| `conflict` | Two tour instances with separate homes: the second sees the conflict; release in the first and retry. |
| `unavailable` | In a Wayland session: unavailable, and no presses. |

## Stages

- **New part,** written in `src/dev/` and promoted after review: `yard_shell/global_shortcuts` (the handle, the registry, and the adapters).
- **Production parts changed,** stamped after review: `yard_app/startup` (installing the service), `yard_test/harness` (the fake), and `yard_shell`'s `Cargo.toml` (`global-hotkey` on macOS and Windows; `x11rb` and `xkeysym` on Linux).

## Parts

- **A:** chords, registrations, delivery, and logging, with the fake.
- **B:** the native adapters and startup.
- **C:** the tour.

## Not in this slice

- Wayland through the portal, media keys, sequences, following keyboard layout changes, and a shared shortcut editor or global entries in `keymap.json`.
- Default shortcuts, starting the application from a shortcut, and changing the desktop's own shortcuts.
