# shortcut-editor: change shortcuts in the app

Item 1 of [YARD#188](https://github.com/Riso-platform-factory/YARD/issues/188). Until now an application's user changes a shortcut only by editing `keymap.json` by hand. Settings are changed in the app, and shortcuts are no exception: Settings gets a **Shortcuts** page, which writes `keymap.json` for the user.

## Design and sources

- **Zed:** `crates/keymap_editor` at the pin is the model: a searchable table of actions with their keys, context, and source; key capture with `cx.intercept_keystrokes`; and `KeymapFile::update_keybinding` (`crates/settings/src/keymap_file.rs`) for how a change is written. YARD follows its rules for the file. Zed's crates are GPL, so YARD reads them as design only.
- **Better than Zed in one place:** the `unbind` written for a default shortcut keeps the keys as the default declares them, with `"use_key_equivalents": true` when the default has it, so it still matches after a keyboard layout change. Zed writes the keys of the current layout.
- **No in-place writer is needed yet.** `keymap.json` accepts no comments, and the workspace's `serde_json` keeps the order of object keys, so the file can be rewritten without losing content or order. Only the user's own spacing and line breaks change. If `keymap.json` ever accepts comments, the writer must keep them first.

## Part A: the model and the writer (`yard_keymap`)

- **`yard_keymap::shortcuts(cx) -> Vec<Shortcut>`** lists every action with a name in the command palette, and every action that has a binding, with:
  - its name and title;
  - its keys (none, one, or more bindings), each with its context and its source (the keymap's `BindingSource`: a default from the shell or the UI kit, an extension by name, or the user);
  - whether a user `unbind` removed a default, whatever other masks (a `null` binding) the file also has.

  It lists the bindings registered through `yard_keymap` (`register_bindings` and the user keymap), which is every binding YARD and its extensions make. Listing logs nothing.
- **`yard_keymap::change_shortcut(cx, path, change) -> Result<ChangeOutcome, ShortcutError>`**, where `change` is one of:
  - **Set** the keys of an action in a context. Changing a default adds a user binding and an `unbind` for the default's keys when they differ. Changing a user binding edits that entry in place. An action that needs an input cannot be set here (`ShortcutError::NeedsInput`), since editing inputs is not in this slice; it can still be removed and restored. An action named by an old name is changed under its current name.
  - **Remove** a binding. Removing a default adds an `unbind`. Removing a user binding deletes that entry; a section left with no `bindings` and no `unbind` goes.
  - **Restore** an action: everything the file says about that action goes (its bindings and its `unbind` entries), and nothing else.
- **The file keeps** its sections, their order, their contexts, every key YARD does not know, and every other action's entries.
- **Refusals:** a file that cannot be read or parsed is not written, and stays byte for byte the same (`ShortcutError::Unreadable`, whose reason never quotes the file). A key written twice in one object counts once, as when the file is read: the last one, which is the one in effect, is kept. A file changed by someone else since it was read is read again and the change applied to the new content once; if it changed again, the change is refused (`ShortcutError::Changed`).
- **Writing:** through `yard_paths` atomic writing that keeps the file's mode, and that writes through a symbolic link to its target, as `yard_settings` does for `settings.json`. The new keymap works at once: the change goes through the same reload as an outside edit ([key-bindings](../key-bindings.md#user-keymap-file)).
- **Conflicts:** `shortcuts(cx)` marks a binding whose keys and context are also bound to another action, naming it. A conflict never blocks a change.
- **Logging:** a `shortcut-change{kind}` group at `info` (`kind` is `set`, `remove`, or `restore`), with a `debug` line `written` or `refused` and the reason. Never a path or the file's content.

## Part B: the Shortcuts page (`settings_editor`)

- **A page of Settings:** "Shortcuts" / "Phím tắt", in the side bar's Preferences group after its settings pages, reached with the keyboard like them. It writes the file whose path `yard_keymap::user_keymap_path(cx)` gives, which `watch_user_keymap` records; an application without a user keymap has no Shortcuts page.
- **Search** over the action's title, its name, and its keys (case- and accent-insensitive, in the current language). An empty result shows "No shortcuts match".
- **One row per action:** its title, its keys as the menus show them, its context when it has one, and its source. A row with a conflict shows a warning naming the other action.
- **Change:** a "Change" button opens key capture in the row. The next key or chord (up to two keystrokes, as the keymap allows) is shown while it is typed and **never runs the shortcut it records**. `enter` saves, `escape` leaves capture without closing the page or saving. "Remove" and "Restore" are buttons in the row; Restore shows only when the file changes that action. An action that needs an input has no "Change" button.
- **When `keymap.json` cannot be read,** a callout at the top of the page says so with its problems ([key-bindings](../key-bindings.md)), and the page's change buttons are disabled.
- **Accessibility:** the rows are a list; each button's name includes the action's title ("Change shortcut for Save"); capture announces "Press the new shortcut".

## Tests

- **A, `crates/yard_keymap/tests/change_shortcut.rs`:** set, remove, and restore, each for a default and for a user binding; an empty section goes; unknown keys and other sections stay in their order; a broken file is refused and stays byte for byte the same; an edit made meanwhile is kept; a symbolic link stays a link; an `unbind` written for a default still matches after a simulated layout change; a conflict is reported and does not block. Logging in its own file, run 20 times, with no path in it.
- **B, `extensions/settings_editor/tests/shortcuts_page.rs`:** search in English and Vietnamese; capture of one key and of a chord; capture does not run the shortcut; `escape` leaves capture and keeps the page; the conflict warning; the callout and disabled buttons for a broken file; keyboard-only use and the accessible names.
- **The runner:** capture and saving on Linux and Windows, since key events and input methods differ.

## Stages

- **A:** a new production part `yard_keymap/shortcuts`, and `yard_keymap/user_keymap` if its reading is shared; stamped after review.
- **B:** `settings_editor/editor` changed and stamped after review.

## Not in this slice

- Editing contexts and action inputs.
- A "Change shortcut" button in the command palette.
- Other editors' keymaps and Vim modes.
- Keeping comments in `keymap.json`, which accepts none.
