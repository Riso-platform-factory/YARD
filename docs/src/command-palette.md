# Command Palette

The Command Palette (`extensions/command_palette`) is a platform extension that lets you search and run any action available at the current keyboard focus.

## Opening the Command Palette

Press `cmd-shift-p` on macOS or `ctrl-shift-p` on Linux and Windows (`command_palette::Toggle`). Pressing the shortcut again, pressing `escape`, or clicking outside closes the palette and restores focus to the element that was focused before opening it.

## Searching and Running Actions

When opened, the palette collects all actions available for the previously focused element (excluding `command_palette::Toggle`, `NoAction`, and `Unbind`) and formats each action name for display (for example, `yard::ToggleZoom` appears as `yard: toggle zoom`). An extension names its own actions in its catalog: for an action `<namespace>::<Name>`, the palette shows the catalog's `<namespace>.action.<name_in_snake_case>` in the current language when that key exists, and the formatted name otherwise.

The palette opens in a `38rem`-wide surface with a list height capped at `24rem` (clamped to the window viewport). Its input placeholder is `Execute a command...`; when nothing matches the query, it displays `No matches`.

- **Filtering and ranking:** Type in the query field to filter actions. Case and accents do not matter: `dong cua so` finds `đóng cửa sổ`. The query is split into words. Every word must be found in the same name, in any order. Spaces at the ends and repeated spaces are ignored. `_` and `::` count as spaces, so `yard::ToggleZoom` and `toggle_zoom` find `yard: toggle zoom`. Each action has two names to search: its label in the current language and its readable action name in English. An action matches when either name matches, and the better rank counts. In the label, the letters of a word may stand apart; in the second name they stand together, with only separators between them. A query word found whole at the start of a word ranks first: `light` finds "Switch Between Light and Dark Theme" before a name that only has its letters scattered. After that, matches that hit word starts, match the leading word start, or have fewer gaps rank higher; ties sort alphabetically by label. The query text is never logged. An empty query, or one of only separators, lists every action by name.
- **Marks:** the letters of a name that the query found are drawn in the accent color (underlined with the system's contrast colors). A command found by its English name only has no marks.
- **Key hints:** Each row shows the key binding currently assigned to that action in the previous focus context, reflecting any overrides from [`keymap.json`](./key-bindings.md#user-keymap-file).
- **Navigation and execution:** Move through matches with `up` and `down`, or `ctrl-p` and `ctrl-n`, wrapping past the top and bottom, and by a page with `pageup` and `pagedown`, which stop at the ends (the actions of [`yard_picker`](./key-bindings.md)). The selected row is scrolled into view. The search runs in the background; `enter` pressed while it runs waits for its result. Press `enter` or click a row to close the palette, restore the previous focus, and dispatch the selected action there.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `command-run` | `action` | Dispatching the selected command after restoring previous focus |
