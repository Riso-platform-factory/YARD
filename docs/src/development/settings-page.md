# settings-page: Settings as a page, complete in the app

Stability row S33 (design review finding P3) with the remaining parts of [YARD#71](https://github.com/Riso-platform-factory/YARD/issues/71). An end-app's user changes every setting in the app, never in `settings.json`.

## Problem

- Settings opens as a modal. YARD has one kind of window, and Settings is meant to be a page in it.
- An object or array value (for example a list of folders, or a map of names to colours) shows "Edit in settings.json" instead of a control.
- There is no search: with several extensions, finding a setting means scrolling every section.
- The `extensions` section (turning a compiled-in extension off) shows its keys without descriptions.
- The editor shows a field as "Modified" only when its value differs from the default. A value the user set equal to the default looks unset and has no Reset, although it pins the behaviour if the default changes later.
- An optional boolean (`null` = follow the system) and an explicit `false` look the same.
- A section the file holds with a value of the wrong shape falls back to defaults silently in the editor; the user cannot see or repair it in the app.

## Contract

1. **A page, not a modal.** `settings_editor` contributes a Settings page to the main window's body through the pages API (`docs/src/development/window-bars.md`). `settings_editor::Open` (Cmd+, / Ctrl+,, the menu item) shows that page in the active window, focusing its search field; opening it again focuses the existing page. Since [page-tabs](./page-tabs.md) the page is a tab in the title bar: it closes with its tab (close button, middle click, `cmd-w` / `ctrl-w`), and the tab selected before it shows again with its focus. Escape no longer closes it, and the page has no close button of its own. The `TODO(settings-ui)` about a separate window is removed.
2. **Search.** A search field filters every section's fields by title, help, and key (case- and accent-insensitive, in the current language). Since [settings-groups](./settings-groups.md) it sits at the top of the side bar, and matches from every page show grouped under "<page> › <sub-group>"; pages with no match are dimmed. An empty result shows "No settings match". The filter does not change any value.
3. **Structured values.** A field whose schema is an array of strings, numbers, or enum values gets a list control: add, remove, reorder (keyboard and pointer), each item edited with the control its item schema implies. An object whose values share one schema (a map) gets a key/value list with the same operations. Other objects show their properties as nested fields. Each change is written through the settings writer as one value, so `Settings::validate` and the type check apply. Deeper or mixed shapes keep "Edit in settings.json" only for developers; the help text says so.
   - **Supported shapes.** Lists and maps of scalars or enums, and objects whose properties are supported shapes. Anything else (a list of lists, a list of objects, a map of lists, a free-form JSON value) shows "Edit in settings.json" with a line saying the editor cannot show this shape.
   - **Item schema.** Every item, map value, new map entry, and nested property uses the control and the parsing of its own schema: a number keeps the range of an ordinary number field, a nullable string saves the text the user typed as a string (`"true"` and `"null"` stay strings), and the "Follow system" choice of an optional enum writes JSON `null`.
   - **Layout.** The form column has a maximum width from the spacing scale. List and map rows wrap their actions under the value when the window is narrow, the labels are long (Vietnamese), or the UI font is large, so every action stays reachable.
4. **Where a value comes from.** Each field knows: the effective value; whether the user's file sets it (an override, even when equal to the default); the default; whether it is locked by policy and why; and whether the saved value is invalid. "Modified" and Reset follow the override, not inequality. An optional boolean offers three choices: On, Off, and "Follow system" (writes `null`).
5. **Repair in the app.** When a field in `settings.json` does not decode into its type (the same check loading uses), or a section has the wrong shape, Settings shows that section with a warning naming the bad key and offers "Reset this section" (removes only that section's bad keys after confirmation, keeping valid keys and other sections) and "Reset this field". Nothing is rewritten without the user's action. On confirmation the file is read again, and only what is still invalid then is removed: a key the user corrected on disk in the meantime is kept. Repair checks the policy of each key it would remove: a key locked by policy is never removed and gets no repair control, while the other bad keys of that section can still be repaired. A section with no default keys (such as `extensions`) can be repaired too.
   - **A broken file** (#186 item 3). When the whole of `settings.json` cannot be read, a warning `Callout` at the top of the page, on every section, gives the line and column, with **Open file**, and **Reset file** under it. Reset asks for confirmation in place (**Confirm reset**, **Cancel**, and a sentence saying the file is kept as a backup, which a screen reader hears too). On confirmation the file is read again: a file the user fixed meanwhile is left as it is. Otherwise its bytes go to a new `<name>.bak` (`.bak.2`, … when taken) beside the configured path, and the file becomes `{}`. The result is announced, naming the backup; focus goes to the section's entry in the navigation, or stays on **Reset file** when the reset is refused. Field errors that said the file could not be read are cleared once it can be read again. A toast from `yard_shell` says the same, with **Open file**, even when Settings is not open ([Settings](../settings.md#a-broken-file)).
6. **Extension descriptions.** The `extensions` section lists each compiled-in extension with its display name and description from the extension's own catalog (`<extension>.title` and `<extension>.description`), falling back to its name.
7. **Logging.** A structured change runs in a `settings-editor-change` group (INFO, field `kind`: `item`, `rename`, `add`, `draft`, `list_action`, or `remove`), with a DEBUG `structured commit completed` line (`kind`: `written`, `unchanged`, or `refused`). A repair runs in a `settings-repair` group (INFO, `kind`: `field`, `section`, or `file`), with DEBUG lines for the targets found and the result. Only kinds and counts are logged: never a key, a value, or the text of an announcement. Control IDs built from map keys use an index, not the key.
8. **Comments.** A change keeps the comments and trailing commas in `settings.json`; only the edited value's bytes change ([Settings](../settings.md#live-reload-and-programmatic-writes)).

## Tests

- Opening Settings from the menu, the key, and the palette shows one page in the active window with the search field focused; closing its tab returns to the previous tab and its focus; Escape does not close it.
- Search filters by title, help, and key, in English and Vietnamese, and "No settings match" when nothing matches.
- A list of strings: add, edit, remove, reorder by keyboard; each change writes one value; an invalid item is refused with the editor's error, and nothing is written.
- A map of string to colour: add and rename a key, refuse a duplicate key.
- A value set equal to its default shows Modified and Reset; Reset removes it from the file.
- An optional boolean writes `true`, `false`, and `null` for its three choices.
- A section with a wrong-shaped value: the warning names the key; "Reset this field" removes only that key; other sections are untouched byte for byte.
- The `extensions` section shows a description from an extension's catalog.

## Parts

`settings_editor/editor` (the page, search, controls, repair), `yard_settings/schema`, `yard_settings/sections`, and `yard_settings/write` (override presence, invalid state, per-key removal), `yard_shell/shell` and `yard_shell/editable_settings` (the page contribution, the `extensions` section), `yard_i18n/catalog`, and `yard_app/startup`. Docs: `settings.md`, the wiki Settings page.
