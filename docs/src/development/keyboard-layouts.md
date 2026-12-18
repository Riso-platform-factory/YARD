# keyboard-layouts: shortcuts that work on every keyboard layout

<p><img src="../images/tours/keyboard_layout_tour.gif" alt="Press layout-aware bracket and shifted shortcuts and watch the recorded action names." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Keyboard layout</b>: Press layout-aware bracket and shifted shortcuts and watch the recorded action names.</sub></p>

YARD's default shortcuts and the ones extensions bind are written for a US keyboard: `cmd-[`, `ctrl-\``, `cmd-shift-z`. On a German, French, or Turkish layout, some of those characters are on other keys or need extra modifiers. A shortcut can then stop working or fire from a different key than the menu shows.

GPUI has the pieces Zed uses:
- **A keyboard mapper** (`cx.keyboard_mapper()`). `KeyBinding::load(.., use_key_equivalents, ..)` builds a binding through it.
- **A layout-change callback** (`cx.on_keyboard_layout_change`).
- **The current layout's id** (`cx.keyboard_layout().id()`).

Zed marks its default keymaps `"use_key_equivalents": true` on macOS. It rebuilds its keymap when the layout's key equivalents (macOS) or its id (Windows) change (`zed/src/zed.rs`, `settings/src/keymap_file.rs`).

## What changes

**Default bindings are written for the US layout and mapped to the current one.**
- **Which bindings:** the shell's, the UI kit's, and those extensions add with `ext.bind_keys`.
- **How they are built:** with key equivalents on every system, as Zed's default keymaps are (`"use_key_equivalents": true` in `default-macos.json` and `default-windows.json`). What that gives depends on GPUI's mapper at the pinned revision.

| System | What GPUI does at the pin | What a user sees |
|---|---|---|
| macOS | Maps a key through the layout's key-equivalent table, the same one Apple's own menus use (for example `[` → `ö` on German). This is Apple's mapping, not a strict physical position. | Shortcuts follow the macOS convention for that layout, and the menus show them as the layout labels them. |
| Windows | With key equivalents, digits and punctuation are found through their US-layout virtual key. Letters are not in GPUI's US table and follow the layout as written. A key the current layout cannot type is logged by GPUI as an `ERROR` and kept unmapped. | Shortcuts on digits and punctuation fire from the US position. Shortcuts on letters follow the layout, so `ctrl-shift-z` uses the German `Z` on QWERTZ. A layout change is detected by its id. |
| Linux | GPUI uses a dummy mapper: keys are bound as written, and no key equivalents are reported. | Shortcuts match the typed character. A layout change does not rebuild anything. `TODO(keyboard-layouts)`: map Linux layouts once GPUI's Linux mapper does. That is waiting on a GPUI pin upgrade (stability roadmap S14). |

**The user keymap stays exact.** By default, bindings in `keymap.json` are taken as written. A section may say `"use_key_equivalents": true` to be mapped like the defaults, as in Zed's keymap files:

```json
[
  { "context": "Shell", "use_key_equivalents": true, "bindings": { "cmd-[": "yard::SelectPreviousTab" } }
]
```

**The layout can change while the application runs.** When it changes, every binding is rebuilt, in the same order as at startup:
1. the shell's defaults;
2. the UI kit's;
3. the extensions';
4. bindings an application installed directly through GPUI;
5. the user keymap.

- **macOS and Linux:** a change counts only when the key equivalents differ.
- **Windows:** a change counts when the layout id differs.
- **The menus:** after a rebuild, by a layout change or by a `keymap.json` reload, the native menus are set again, so their shortcut labels match. Every menu install, including the one a language change makes, records the bindings it was made with. `yard_app` does this through one function; an application that sets the native menus itself calls `yard_keymap::menus_installed(cx)` after it. They are set only when the bindings differ from those the menus were last set with (so a binding added directly through GPUI after startup reaches the menus on the next rebuild). A binding added after startup without a full rebuild (the fast path) sets them too. GPUI on macOS keeps every menu action it is given for the whole process, so setting identical menus again would only grow memory.
- **Limits of what the tests can show:** GPUI's test platform has a dummy mapper. The real `KeyBinding::load` path, with its key-equivalent flag, is checked only on a desktop. The tests drive the mapping through a doc-hidden seam.

**Which binding wins.** GPUI picks by context depth first, as Zed does: a binding in a deeper context, such as a text input inside the shell, wins over one in a shallower context. At the same depth, the order above decides: the user's keymap wins over extensions, which win over the UI kit and the shell.

**Bindings are kept as written.**
- **What is kept:** to rebuild, YARD keeps every binding as its keystrokes text, action, context, and whether it uses key equivalents. It does not keep the built `KeyBinding`.
- **Repeated registrations:** registering the same binding again keeps one copy.
- **Bindings installed directly through GPUI** (`cx.bind_keys`, for example by a third-party view) are kept across rebuilds, in their place. YARD's own code registers through `yard_keymap`. One limit: a direct binding that is an exact copy of a registered one (same keys, context, and action value) cannot be told apart from it, and may move among the direct bindings on a rebuild.
- **Every path builds the same way.** Startup, a `keymap.json` reload, and a layout change apply the same rules. A binding that cannot be built is refused with an `INFO` everywhere. A `keymap.json` that cannot be read is still a `WARN`, as before.

## Logging

| Group | When |
|---|---|
| `keyboard-layout{layout}` | at startup: the layout id and name at `debug` |
| `keyboard-layout-change{layout}` | a layout change that changes bindings; `debug` with the count of bindings rebuilt. A callback with nothing changed logs only at `trace`. |
| `keymap-reload` (existing) | unchanged; it also rebuilds through the same path |

A binding that cannot be built for the current layout is skipped with an `INFO` naming it, and the others still bind. An unmappable character is an expected refusal, not an error.

## Tests

- **Every default binding is kept as written,** and a rebuild produces the same bindings in the same order: defaults, then the UI kit, then extensions, then the user keymap.
- **macOS:** defaults are built with key equivalents. The user keymap is built without them unless its section says `"use_key_equivalents": true`.
- **A simulated layout change** (call the rebuild entry point the code exposes for tests) rebuilds everything once:
  - menus are refreshed;
  - a change with identical equivalents rebuilds nothing.
- **A binding that fails** for a layout is skipped with an `INFO`, and the rest bind.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/keyboard_layout_tour`. With `KEYBOARD_LAYOUT_TOUR=1` it shows a card with:
- the current layout id and name;
- the number of bindings;
- the last action fired by three shortcuts: `cmd-[`, `cmd-shift-z`, and `ctrl-\``, or their Windows and Linux forms.

The card updates when the layout changes.

**Checking by hand:**
- Switch the system layout (for example to German or French) and press the shortcuts.
- The lead does not change the system layout on the user's machine. That check is the user's, or a runner's.

## Stages

- **Production parts changed, stamped after review:** `yard_keymap`'s parts, `yard_shell/shell` (`bind_default_keys`, `Extension::bind_keys`), `yard_ui` parts that bind keys, and `yard_app/startup`.
- **New code** that is a part of its own is written in `dev/` and promoted after review.

## Not in this slice

- Remapping shortcuts per layout by hand.
- A keymap editor.
- Showing the physical key in a key-binding UI.
