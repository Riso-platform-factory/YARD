# app-lifecycle: staying alive without windows, reopening, and standard menus

<p><img src="../images/tours/lifecycle_tour.gif" alt="Lifecycle tour: Inspect the window with the keep-alive policy enabled" width="960" /></p>
<p><sub><code>LIFECYCLE_TOUR=keep-alive cargo run -p yard dev</code>: Inspect the window with the keep-alive policy enabled. Closing its final window in a native run leaves the application running.</sub></p>

Before this slice YARD quit on every system when the last window closed, never handled a click on the Dock icon, and the sample and new apps had no standard Edit and Window menus. GPUI itself never quits on its own, so this is YARD's choice to make.

On macOS an application normally stays alive after its last window closes, and a click on the Dock icon opens a window again. A tray application (#17) must stay alive on every system. YARD now does both by default and gives the sample and new apps the standard menus.

## Design

- **Zed's model,** which is also Electron's and the platforms' own conventions:
  - Zed's `OnLastWindowClosed::PlatformDefault` (`crates/zed/src/zed.rs`) keeps a macOS app alive and quits on Linux and Windows;
  - GPUI's `App::on_reopen` reopens a window;
  - Zed's `app_menus.rs` gives the standard menus.
- **The sources** are in the proposal and the research (`~/riso-codex/out/app-lifecycle-research.txt`).

The slice is built and committed in two parts.

## Part A: the lifecycle

### What a developer writes

```rust
// in the app's startup, or an extension's init
yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit); // a single-window macOS utility

// a tray extension: only while the system shows its icon
let keep_alive = ext.clone();
ext.on_tray_status(cx, move |status, cx| {
    keep_alive.set_keep_alive(status == TrayStatus::Shown, cx);
});
```

- **`LastWindowPolicy`** has three values:
  - `PlatformDefault`: stay alive on macOS, quit on Linux and Windows. It is the default.
  - `Quit`: always quit.
  - `KeepAlive`: always stay alive.
- **`Extension::set_keep_alive(bool, cx)`:** while any extension keeps the app alive, closing the last window does not quit, whatever the policy. A tray extension follows its [`TrayStatus`](./tray.md) with it and clears it on `remove_tray`, so a tray extension alone never keeps an invisible process on a desktop without a tray. The application's policy, or another extension's keep-alive, can still keep a windowless process running.
- **The policy is set in Rust, not in `product.toml`:** it is behavior at runtime, not packaging.

### What happens

- **The last window closes:** the close guard (#25) and session saving work as today. Then, if the policy and the keep-alive say so, the app quits; otherwise it stays alive with no window.
- **While alive with no window:**
  - pending saves of `state.json` are written, not dropped;
  - `yard::Quit` (and `cmd-q` on macOS) quits as usual.
- **Reopening:** a click on the Dock icon (GPUI's `on_reopen`) with no window open reopens the last closed window, with its layout, bounds, and node state, kept by the session. If there is none, it opens a fresh window. With a window open, it does nothing.
  - On Linux and Windows, a second launch of an app alive with no window does the same, through the single-instance path. It reopens the window first, then delivers the launch's URLs and files, so their handlers find a window. With a window open, it delivers first and then activates, as before.
  - The reopened window is the main window, so `layout.json` and `window.json` keep being saved.
- **`yard::NewWindow`** works with no window open: it is handled by the application, not only by a window. A tray menu's "New Window" therefore works too. An action dispatched when no live window remains reaches the application's handlers, even while GPUI still reports the closed window as the active one:
  - the menu bar and the tray menus go through `yard_shell::dispatch_action(cx, action)`, which sends the action to the application when the active window is gone, and to GPUI as usual otherwise. A tray action still prefers a live window (the one at click time, then the active, the last active, or the first) and falls back to `dispatch_action` only when no window can take it. The single-instance path reopens directly;
  - an application or extension that dispatches an action itself while it may have no window uses `yard_shell::dispatch_action` too;
  - `yard_shell::set_app_action_handler::<A>(cx, handler)` registers the application-level handler for an action of its own, as YARD does for `NewWindow` and `Quit`. An action has at most one: a second registration for the same action, YARD's own included, logs an `ERROR` and is ignored, as a second `on_open_url` is.

### Logging

- **`last-window-closed{policy, keep_alive}`** surrounds the decision, with `debug!("quitting")` or `debug!("staying alive")`.
- **`app-reopen{windows}`** surrounds a reopen, with `debug!("restoring last window")`, `debug!("opening default window")`, or `debug!("window already open")`.
- **`keep-alive-set{extension, keep_alive}`** and **`last-window-policy-set{policy}`** surround a change.

### Tests

- **The reopen is testable:** GPUI's test platform does not simulate a Dock click, so the reopen is a function, `yard_shell::reopen(cx)`, which `on_reopen` calls, and tests call it directly.
- **What is tested:**
  - each policy on each system's default;
  - the keep-alive alone and with each policy;
  - closing the last window with and without a close guard;
  - a reopen restoring the last window's layout and state, a reopen with no kept window, and a reopen with a window open;
  - the reopened window saving `layout.json` and `window.json`;
  - `NewWindow` with no window;
  - the single-instance reopen;
  - `state.json` saved while windowless;
  - logging in a file of its own, run 20 times.

### The test extension, `examples/lifecycle_tour`

In `cargo run -p yard dev` it is the **Lifecycle** tab, with a **Run in its own window** button per case; with `LIFECYCLE_TOUR` set it runs as below. With a case:
- `keep-alive`: it calls `set_keep_alive(true)`;
- `quit`: it sets `LastWindowPolicy::Quit`.

The lead closes the window, checks the process, clicks the Dock icon, and checks the reopened window.

## Part B: the standard menus

- **The text input's edit actions become public** in `yard_ui::text_input` (`Undo`, `Redo`, `Cut`, `Copy`, `Paste`, `SelectAll`), keeping their action names, so existing bindings and palette names do not change.
- **New window actions in `yard_shell`:**
  - `Minimize` (`cmd-m` on macOS), `Zoom`, and `CloseWindow` (`cmd-shift-w`, or `ctrl-shift-w` elsewhere; `cmd-w` is left for closing a tab);
  - on macOS, `HideApp` (`cmd-h`), `HideOthers` (`alt-cmd-h`), and `ShowAll`.
- **The menus of the sample app and the `new-app` template:**
  - the app menu: on macOS, `Hide <Name>`, `Hide Others`, `Show All`, and a separator; then `Quit <Name>`;
  - File: New Window, Close Window;
  - Edit: Undo, Redo, Cut, Copy, Paste, Select All, as `MenuItem::os_action`, disabled when no text input has the focus. All six work in YARD's text inputs. Cut, Copy, Paste, and Select All also reach native panels (an open or save dialog), because GPUI sends them as `cut:`, `copy:`, `paste:`, `selectAll:`; Undo and Redo do not yet, because GPUI at the pinned revision routes them through its own handler instead of `undo:`/`redo:` (`gpui_platform_macos/src/platform.rs:370`). `TODO(app-lifecycle): Undo and Redo in native panels. Unblocked by GPUI sending undo:/redo:.`
  - View: as today;
  - Window: Minimize, Zoom. On macOS its name stays the literal `"Window"`, so macOS keeps it as the Window menu, as #21 does.
- **Strings:** every new menu item has English and Vietnamese strings in the catalogs of the app that builds the menus (the sample app's, and the `new-app` template's `en.json` and `vi.json`), and every new action a name in the palette's catalogs. `yard_shell`'s catalogs keep only what the shell itself shows, such as the macOS Window menu's title.
- **Linux and Windows draw no menu bar.** The actions still work from their keys and the palette.

### Tests

- the menus built for each system;
- each new action;
- the `os_action`s;
- the new template building and its menus;
- the catalogs complete in English and Vietnamese.

The lead checks the real macOS menu bar: Edit in a text input, Window, Hide.

## Stages

- **Part A** changes in place: `yard_app/startup`, `yard_shell/shell`, `yard_shell/session`, `yard_shell/instance`, and `yard_shell/tray`.
- **Part B** changes in place:
  - `yard_ui/text_input`, `yard_shell/shell`;
  - `command_palette/palette` and the catalogs;
  - `app/yard`'s menus;
  - the `new-app` template (tooling).

They are stamped again after each part's review, by the standing approval.

## Not in this slice

- **The Services submenu** (`SystemMenuType::Services`). GPUI at the pinned revision passes a menu item where AppKit expects a menu (`gpui_platform_macos/src/platform.rs:459`), which needs checking or a GPUI fix. `TODO(app-lifecycle)`.
- **Bring All to Front.** Zed does not have it either.
- **A drawn menu bar on Linux and Windows.** That is row #58, [app-menu-bar](./app-menu-bar.md).
