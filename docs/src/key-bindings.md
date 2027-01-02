# Key Bindings

<p><img src="images/tours/keys_tour.gif" alt="Keys tour: Press the window shortcut twice and watch both cards receive the ping" width="960" /></p>
<p><sub><code>KEYS_TOUR=all cargo run -p yard dev</code>: Press the window shortcut twice and watch both cards receive the ping.</sub></p>

Every visible layout node can take keyboard focus, and actions run against the focused node or the active window. YARD binds Zed-style defaults at startup and lets users override, add, or remove bindings in `keymap.json` with live reload.

## Default Key Bindings

### Shell and Command Palette

| Action | macOS | Linux and Windows | Context | Description |
|---|---|---|---|---|
| `yard::ToggleZoom` | `shift-escape` | `shift-escape` | `Shell` | Zoom the focused node to fill the body, or zoom out |
| `yard::Hide` | *(unbound)* | *(unbound)* | `Shell` | Hide the focused node |
| `yard::SelectNextTab` | `cmd-}`, `alt-cmd-right` | `ctrl-pagedown` | `Shell` | Select the next tab in the focused node's tab container |
| `yard::SelectPreviousTab` | `cmd-{`, `alt-cmd-left` | `ctrl-pageup` | `Shell` | Select the previous tab in the focused node's tab container |
| `yard::FocusLeft` | `cmd-k cmd-left` | `ctrl-k ctrl-left` | `Shell` | Move focus to the visible leaf node to the left |
| `yard::FocusRight` | `cmd-k cmd-right` | `ctrl-k ctrl-right` | `Shell` | Move focus to the visible leaf node to the right |
| `yard::FocusUp` | `cmd-k cmd-up` | `ctrl-k ctrl-up` | `Shell` | Move focus to the visible leaf node above |
| `yard::FocusDown` | `cmd-k cmd-down` | `ctrl-k ctrl-down` | `Shell` | Move focus to the visible leaf node below |
| `yard::SplitLeft`, `SplitRight`, `SplitUp`, `SplitDown` | `cmd-k left`, `right`, `up`, `down` | `ctrl-k left`, `right`, `up`, `down` | `Shell` | Split the selected tab out of its tabs container, on that side |
| `yard::MoveTabLeft`, `MoveTabRight`, `MoveTabUp`, `MoveTabDown` | `cmd-k shift-left`, `shift-right`, `shift-up`, `shift-down` | `ctrl-k shift-left`, `shift-right`, `shift-up`, `shift-down` | `Shell` | Move the selected tab to the tabs container on that side, or split it out when there is none |
| `yard::GrowPaneWidth`, `ShrinkPaneWidth` | `ctrl-alt-=`, `ctrl-alt--` | `ctrl-alt-=`, `ctrl-alt--` | `Shell` | Make the pane around the focus wider or narrower |
| `yard::GrowPaneHeight`, `ShrinkPaneHeight` | `ctrl-alt-+`, `ctrl-alt-_` | `ctrl-alt-+`, `ctrl-alt-_` | `Shell` | Make the pane around the focus taller or shorter |
| `yard::ResetPaneSizes` | `ctrl-alt-0` | `ctrl-alt-0` | `Shell` | Give the rows and columns around the focus their even shares again |
| `yard::IncreaseInterfaceSize` | `cmd-=`, `cmd-+` | `ctrl-=`, `ctrl-+` | `Shell` | Make the whole interface larger, in steps of 10% up to 300% ([Interface size](./themes.md#interface-size)) |
| `yard::DecreaseInterfaceSize` | `cmd--` | `ctrl--` | `Shell` | Make the whole interface smaller, down to 50% |
| `yard::ResetInterfaceSize` | `cmd-0` | `ctrl-0` | `Shell` | Return to 100% |
| `yard::ToggleThemeMode` | *(unbound)* | *(unbound)* | `Shell` | Switch between the light and the dark theme |
| `yard::NewWindow` | `cmd-shift-n` | `ctrl-shift-n` | `Shell` | Open a new window |
| `yard::Dismiss` | `escape` | `escape` | `ModalLayer` | Close the open modal |
| `yard::Quit` | `cmd-q` | `ctrl-q` | *(global)* | Quit the application |
| `command_palette::Toggle` | `cmd-shift-p` | `ctrl-shift-p` | `Shell` | Open or close the [Command Palette](./command-palette.md) |
| `yard_picker::SelectPrevious` | `up`, `ctrl-p` | `up`, `ctrl-p` | `YardPicker` | Move selection up in a searchable list, such as the command palette |
| `yard_picker::SelectNext` | `down`, `ctrl-n` | `down`, `ctrl-n` | `YardPicker` | Move selection down in a searchable list |
| `yard_picker::PageUp` | `pageup` | `pageup` | `YardPicker` | Move selection up by a page |
| `yard_picker::PageDown` | `pagedown` | `pagedown` | `YardPicker` | Move selection down by a page |

### Window Regions

| Action | macOS | Linux and Windows | Context | Description |
|---|---|---|---|---|
| `yard::ToggleLeftSideBar` | `cmd-b` | `ctrl-b` | *(global)* | Open or close the left side bar |
| `yard::ToggleRightSideBar` | `cmd-alt-b` | `ctrl-alt-b` | *(global)* | Open or close the right side bar |
| `yard::SelectNextPage` | `ctrl-tab` | `ctrl-tab` | `Shell` | Select the next [page tab](./development/page-tabs.md) in the title bar, wrapping around |
| `yard::SelectPreviousPage` | `ctrl-shift-tab` | `ctrl-shift-tab` | `Shell` | Select the previous page tab, wrapping around |
| `yard::CloseTab` | `cmd-w` | `ctrl-w` | `Shell` | Close the selected page, or with no page open the selected tab of the [tabs container](./layout.md#tab-bar-behavior) around the focus (with neither, it does nothing) |
| `yard::ReopenClosedTab` | `cmd-shift-t` | `ctrl-shift-t` | `Shell` | Put back the last layout tab the user closed, then the one before it |
| `yard::ClosePage` | *(none)* | *(none)* | `Shell` | Close the selected page only |
| `yard::FocusNextRegion` | `f6` | `f6` | *(global)* | Move the focus to the next [region](./layout.md#focus) that holds something focusable |
| `yard::FocusPreviousRegion` | `shift-f6` | `shift-f6` | *(global)* | Move the focus to the previous region |

Directional focus chords (`cmd-k cmd-left`, etc.) wait for the second keystroke until another key is pressed or the focus moves. The status bar, when it is visible, shows the keys pressed so far. Focus moves by `4px` probes from the midpoint of the focused node's edge, crossing container chrome such as tab bars, and stops without wrapping when no leaf node lies in that direction.

The split, move, and size keys do what the mouse does with a tab or a divider, under the same [rules](./layout.md#from-the-keyboard).

The page and tab actions of this table do nothing while a modal is open. `yard::SelectNextTab` and `yard::SelectPreviousTab` are not page actions: they target the nearest ancestor `yard.tabs` container of the focused node, wrap around past the first or last tab, exit zoom if a zoomed node lives inside that container, and move the keyboard focus into the content of the new tab ([Focus in tabs](./layout.md#tab-bar-behavior)).

### Text Input

Single-line text inputs (`TextInput` context) bind standard editing, selection, clipboard, and undo keys for each operating system:

- **All platforms:** `backspace`, `shift-backspace`, `delete`, `left`, `right`, `home`, `end`, `shift-left`, `shift-right`, `shift-home`, `shift-end`, `enter`.
- **macOS:** `alt-backspace`/`alt-delete` (delete word back/forward), `cmd-backspace` (delete to line start), `cmd-delete`/`ctrl-k` (delete to line end), `ctrl-h`/`ctrl-d` (delete back/forward), `alt-left`/`alt-right` (word), `ctrl-b`/`ctrl-f` (left/right, selecting with `shift`), `cmd-left`/`cmd-right` and `ctrl-a`/`ctrl-e` (line start/end), `alt-shift-left`/`alt-shift-right` (select word), `cmd-shift-left`/`cmd-shift-right` and `ctrl-shift-a`/`ctrl-shift-e` (select to line start/end), `cmd-a` (select all), `cmd-c`/`cmd-x`/`cmd-v` (copy/cut/paste), `cmd-z`/`cmd-shift-z` (undo/redo).
- **Linux and Windows:** `ctrl-backspace`/`ctrl-delete` (delete word back/forward), `ctrl-left`/`ctrl-right` (word), `ctrl-shift-left`/`ctrl-shift-right` (select word), `ctrl-a` (select all), `ctrl-c`/`ctrl-x`/`ctrl-v` and `ctrl-insert`/`shift-delete`/`shift-insert` (copy/cut/paste), `ctrl-z`/`ctrl-y`/`ctrl-shift-z` (undo/redo).

## Focus Tracking and Layout Action Refusals

When keyboard focus sits inside nested components, YARD resolves the **innermost** shown non-frame node containing focus. Extensions can query focus, bounds, and tab selection directly:

- `yard_shell::focused_node(window, cx) -> Option<NodeId>`: innermost shown non-frame node containing keyboard focus.
- `yard_shell::node_bounds(cx, node) -> Option<Bounds<Pixels>>`: last drawn bounds of a shown node.
- `yard_shell::selected_tab(cx, tabs) -> Option<NodeId>`: currently selected child of a `yard.tabs` container.

When the focused control goes away, the focus moves to the nearest part around it that is still drawn and can take it, within the same node, page, or side bar view. So the node's keys keep working after a row or a button is removed. When the whole node is hidden or removed, the focus moves to the node beside it; when a side bar closes, to the control that last had it in the body; otherwise to the window. While a modal is open, the focus stays inside it.

Expected refusals inside `layout-action` log at `INFO` without changing focus or layout:

- No node has keyboard focus (`no node has the focus`).
- The focused node has no drawn bounds (`no bounds for the focused node`).
- Directional focus finds no visible leaf node in that direction (`no node on the left`, `no node on the right`, `no node above`, or `no node below`).
- Tab switching finds no enclosing `yard.tabs` container (`no tabs container holds it`), or the container has zero or one shown tab (`no tabs`, `one tab`).
- A split or a move would leave the tabs container with no shown tab (`no other shown tab would remain`), or the layout rules refuse it (`the layout rules refused the drop`).
- A size change finds no row or column to resize, no room left, or nothing to reset (`no row to resize`, `no column to resize`, `no room to resize`, `no changed sizes`).
- A split, move, or size key is pressed while a node is zoomed (`a node is zoomed`).

## User Keymap File

Custom bindings live in `keymap.json` inside the application's config directory (see [Product Config](./building/product-config.md#application-directories)). The file uses Zed's keymap format: a JSON array of objects, each with an optional `context` predicate, an optional `unbind` map, and a `bindings` map.

```json
[
  {
    "context": "Shell",
    "bindings": {
      "shift-escape": null,
      "cmd-shift-z": "yard::ToggleZoom",
      "cmd-alt-shift-h": "yard::Hide"
    }
  },
  {
    "bindings": {
      "cmd-q": ["zed::Unbind", "yard::Quit"]
    }
  }
]
```

Binding values take three forms:

- `"namespace::ActionName"`: bind the keystroke to a unit action.
- `["namespace::ActionName", <input>]`: bind the keystroke to an action with JSON input passed directly to GPUI (`App::build_action`), which may be any JSON value (not only an object). For targeted removal, `["zed::Unbind", "<action>"]` removes the default binding of that specific action for those keystrokes.
- `null`: bind GPUI's `NoAction`, disabling the entire keystroke in that context.

An `unbind` map removes default bindings: `{ "unbind": { "cmd-q": "yard::Quit" } }` does the same as `["zed::Unbind", "yard::Quit"]` in `bindings`. It is read before the `bindings` of its section, and its values are action names (or an action name with its input, of which only the name counts), never `null` and never `zed::Unbind`. To remove a default shortcut on a keyboard that is not US, add `"use_key_equivalents": true` to the section.

### Precedence and Validation

- Bindings are loaded in order: shell defaults, the UI kit's, extension defaults, bindings installed directly through GPUI, then `keymap.json`. At the same context depth, later bindings win, so user bindings override defaults.
- A more specific (deeper) key context takes precedence over a broader context such as `Shell`.
- A missing `keymap.json` is normal and uses defaults only.
- If the file cannot be read, is not valid JSON, or is not a JSON array, YARD logs a `WARN` and keeps the shortcuts it last loaded from the file; at startup only the defaults are bound. If an individual section, context predicate, keystroke, or action name is invalid, YARD logs a `WARN` and skips that entry while still loading the remaining valid bindings. A key a section does not know (anything other than `context`, `use_key_equivalents`, `unbind`, and `bindings`) is a `WARN`, and the rest of the section loads.
- **A renamed action keeps working.** An action's former name, declared by its extension (see [Extensions](./building/extensions.md#renaming-an-action)), binds and unbinds the action under its current name. The diagnostic log has one `WARN` per former name per run, `keymap.json: action <old> was renamed to <new>`, and the lifecycle trace has a `WARN` inside `keymap-load` each time the file is read. YARD never rewrites `keymap.json`; the Shortcuts page lists the action under its current name, and a shortcut changed there is written with that name.
- **Mistakes are shown.** One warning toast says that the file could not be read, or how many entries were skipped and why the first one was. It changes with the next reload, and closes when the file is right. Every mistake is in the diagnostic log.

## Keyboard Layouts

Default shortcuts are written for the US layout and built with **key equivalents**, as Zed's default keymaps are, so they follow the current keyboard layout:

- **macOS:** shortcuts follow the layout's key-equivalent table, the one Apple's menus use. The menus show them as the layout labels them.
- **Windows:** shortcuts on digits and punctuation fire from the key at the US position. Shortcuts on letters follow the layout.
- **Linux:** GPUI has no layout mapper yet. Shortcuts match the typed character.

**Bindings in `keymap.json`** are taken exactly as written. A section can ask to be mapped like the defaults:

```json
[
  { "context": "Shell", "use_key_equivalents": true, "bindings": { "cmd-[": "yard::SelectPreviousTab" } }
]
```

**When the layout changes** while the application runs, every binding is rebuilt in the order above, and the menus are set again if their shortcuts changed. A binding that cannot be built for the current layout is skipped with an `INFO`.

See [keyboard-layouts](./development/keyboard-layouts.md) for every rule.

## Live Reload

YARD checks `keymap.json` once every second while the application runs, reading it off the UI thread, once per check. When the file changes (or is created or deleted), YARD uses those same contents. When the file can be used, YARD clears all active key bindings, re-applies the saved shell and extension defaults, and binds the file's shortcuts. When it cannot, nothing changes. A deleted file can be used: it has no shortcuts.

An application changes `keymap.json` for its user with `yard_keymap::shortcuts` (every action with its keys in effect, their source, their conflicts, and the defaults the user removed) and `yard_keymap::change_shortcut` (set, remove, or restore one action's shortcut). The file keeps its sections, their order, their contexts, and their unknown keys; a removed default gets an `unbind` with the default's own keys, so it still matches after a layout change. The change takes effect through the same reload as an edit by hand ([Shortcut Editor](./development/shortcut-editor.md)).

The user does this on the **Shortcuts** page of Settings: search by title, name, or keys, press **Change** and then the new key or chord (it does not run while it is captured), `enter` to save or `escape` to cancel, and **Remove** or **Restore** a shortcut. When `keymap.json` cannot be read, the page says so and its buttons are disabled.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `focus-change` | `node` | Keyboard focus moves to a layout node |
| `layout-action` | `action`, `node` | Running a shell layout or focus action |
| `keys-bind` | `count` (plus `extension` for extensions) | Binding shell or extension default keys |
| `keymap-load` | `path` | Loading `keymap.json` |
| `keymap-watch` | `path` | Starting the `keymap.json` watcher |
| `keymap-reload` | `path` | Re-applying defaults and reloading `keymap.json` on change |
