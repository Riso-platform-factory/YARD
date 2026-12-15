# starter-settings: a new app has Settings

Stability row S25 (design review finding P2). An end-app's settings are changed in the app, through the `settings_editor` extension. No one edits `settings.json` in another editor.

## Problem

- The sample app includes `settings_editor` and opens it with Cmd+, (macOS) or Ctrl+, (Windows, Linux) or from the command palette, but no menu shows it.
- An app made by `cargo xtask new-app` does not include `settings_editor`. Its user has no way to change a setting.
- Pocket Tasks, the worked example, registers `tasks.show_done` as a plain section, and its README tells the user to edit `settings.json` by hand.
- A `TODO(settings-ui)` in `yard_settings` proposes adding a `$schema` key to every user `settings.json`. It would serve only an outside JSON editor, which is not how settings are changed.

## Contract

1. **The starter includes the editor.** The template's `Cargo.toml` depends on `settings_editor`, and `src/startup.rs` lists `("settings_editor", settings_editor::init)` in `EXTENSIONS`. Removing Settings means removing three lines: the dependency, the `EXTENSIONS` entry, and the menu item; the template's comment says so.
2. **A Settings menu item.** The application menu (the menu named after the product, on every system) has `Settings…` (`app.menu.settings`, English and Vietnamese) bound to `settings_editor::Open`, so the menu shows Cmd+, or Ctrl+,. It is the first item of the application menu on every system (YARD has no About item), followed by a separator. The sample app's menus get the same item. The menu builds the item only while `settings_editor` is in `EXTENSIONS`.
3. **Pocket Tasks has an editable setting.** `tasks` registers `TaskSettings` with `register_editable_settings`, with a title and help in its catalog, so `Show completed tasks` appears in Settings. The editor looks up an extension field's title and help in that extension's catalog (a fallback after its built-in labels), so any extension's settings can be translated. The README tells the user to change it in Settings and drops the `settings.json` instructions.
4. **No `$schema` in user files.** YARD never adds `$schema` to `settings.json`: the TODO that proposed it and its link are removed. An existing `$schema` key written by hand is left as it is, like any unknown key. The schema file itself is still written for developers and administrators.
5. **Settings stays the editor's current view** for now: it opens where it opens today. Turning it into a page of the main window, and removing `TODO(settings-ui)` about a separate window, is part of the batch that finishes YARD#71.

## Tests (before the code)

- `xtask`: a generated app's `Cargo.toml` and `src/startup.rs` include `settings_editor`; its menus contain `Settings…` bound to `settings_editor::Open` in the application menu, in English and in Vietnamese. The generated app's own startup test checks the same (so the ignored `new_app_builds` test, run in every full check, covers it).
- The sample app: its application menu has the same item.
- Pocket Tasks: the described sections include `tasks` with `show_done`; changing it through `yard_settings::write_value` hides completed tasks while the app is open; the README no longer mentions editing `settings.json`.
- `yard_settings`: writing a value to a `settings.json` without `$schema` does not add one; a file that has one keeps it unchanged (this holds today; the test guards it).

## Parts

The template (not stamped; covered by the `xtask` tests), `yard/menus`, `settings_editor/editor` (the catalog fallback), `yard_settings/schema` (the TODO's removal), and Pocket Tasks (an example, not stamped). Docs: `getting-started.md`, `building/extensions.md` (editable settings), the Pocket Tasks README, and `settings.md`.
