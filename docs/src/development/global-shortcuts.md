# global-shortcuts: system-wide shortcuts through the handle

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
- **Wayland,** and a mixed session even with XWayland: unavailable. The `GlobalShortcuts` portal needs per-desktop consent and identity and waits for a later slice (`TODO(global-shortcuts-wayland)`).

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

## Logging

| Group | When |
|---|---|
| `global-shortcut-register{extension, backend}` | a shortcut is registered; it ends with a `debug` line carrying `result`; refusals are an `info` |
| `global-shortcut-unregister{extension, backend, cause}` | it is released: `drop` (also when an extension drops the old one to change it), `close`, or `quit` |

Native work for a registration (the X11 worker's grabs and rollback included) runs inside its group. A request dropped before the system granted it opens no `global-shortcut-unregister` group; a grant that arrives later is released inside one. A press logs at `trace` with fixed fields. No chord, id chosen by the extension, label, native error text, window, or other application appears in any line.

## Tests

- **Handle,** with an in-memory native seam: chord parsing and refusals, two extensions apart, each error, one callback per press in order, releases and stale presses dropped, register-drop-register races, a callback that registers or drops, release on quit.
- **Adapters:** platform selection (Wayland with `DISPLAY` set, an unknown session, no service) without changing the process environment; key and status mapping; on Xvfb, a checked grab, a conflict from a second connection, a press through XTEST, the lock variants, a lost connection, and taking a released chord; letters and digits as well as F-keys; a held key not repeating; two shortcuts held overlapping; presses with Caps Lock and Num Lock on; rollback when the last variant fails; a non-default modifier map; release while the key is held; cancelling a request in flight; quit ungrabbing and stopping the worker. The Windows and macOS key tables are checked entry by entry; consecutive release failures, also first met at quit.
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

Done. `yard_shell/global_shortcuts` is production (promoted `dc2e862`): the handle, the registry, the memory fake, and the logging (part A, `a85fe0e`), and the macOS, Windows, and X11 adapters with startup (part B, `fb6b1fc`). Production parts changed and stamped after review: `yard_app/startup` (installing the service), `yard_test/harness` (the fake), and `yard_shell`'s `Cargo.toml` (`global-hotkey` on macOS, and as a test dependency on Windows; `x11rb` and `xkeysym` on Linux). The tour is `11ca088` and stays in `app/yard/src/dev/review.rs`. The X11 suites run only on Linux with Xvfb, and presses from another application are checked by a person (YARD-testing).

## Parts

- **A:** chords, registrations, delivery, and logging, with the fake.
- **B:** the native adapters and startup.
- **C:** the tour.

## Not in this slice

- Wayland through the portal, media keys, sequences, following keyboard layout changes, and a shared shortcut editor or global entries in `keymap.json`.
- Default shortcuts, starting the application from a shortcut, and changing the desktop's own shortcuts.
