# Settings

<p><img src="images/tours/settings_tour.gif" alt="Settings: Increase the registered size setting twice and watch the displayed value update." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Settings</b>: Increase the registered size setting twice and watch the displayed value update.</sub></p>

Application and extension settings live in a single JSON file, `settings.json`, inside the application's config directory (see [Product Config](./building/product-config.md#application-directories)). Settings are organized into named top-level sections and reload automatically when the file changes.

The user changes settings inside the application, in Settings (Cmd+, on macOS, Ctrl+, on Windows and Linux, or the first item of the application menu), which the `settings_editor` extension provides. Settings opens as a tab. Its side bar holds the search field and the pages in groups (Preferences: General, Appearance, Accessibility, Shortcuts; System: Network, Extensions; then the application's own sections under its name); each page shows its sub-groups as framed cards of rows, with rarely used settings under "Advanced" ([settings-groups](./development/settings-groups.md)). A saved value that breaks the published schema, at any depth, is shown as invalid with a repair control. The file is the storage, not the interface: YARD never adds a `$schema` key to it, and the schema file it writes next to it is for developers and administrators.

## File Format

`settings.json` is a JSON object. Comments (`//` and `/* */`) and trailing commas are allowed; a key that appears twice in one object makes the file unreadable. Each top-level key corresponds to a registered settings section, such as `theme` or an extension's name:

```json
{
  "theme": {
    "mode": "system",
    "dark": "One Dark",
    "light": "One Light",
    "ui_font_size": 16,
    "ui_density": "default"
  }
}
```

- Missing fields inside a section fall back to that section's defaults.
- Unknown top-level keys (for example, settings belonging to an extension not loaded in this build) are ignored on read and preserved when the application writes to `settings.json`.

## Validation and Fallback

- If `settings.json` does not exist, every section uses its defaults.
- If `settings.json` is unreadable, invalid JSON (comments and trailing commas aside), not a JSON object, or has a duplicate key, YARD logs a `WARN` and uses defaults at startup (or keeps the previous valid values during a reload).
- If one section has an invalid field type or value, YARD logs a `WARN` naming the section and falls back to defaults at startup (or keeps that section's previous value during a reload). All other valid sections still apply.

## Turning Extensions Off

The `extensions` section turns off an extension that the application was built with, without a rebuild:

```json
{
  "extensions": {
    "command_palette": false
  }
}
```

- `false` turns an extension off; `true` or no entry leaves it on. The name is the extension's name in the application's list.
- The change applies at the next start: the extension's code does not run, so none of its views, actions, key bindings, or URL handling exist. Changing the section while the application runs logs `applies at the next start` in the lifecycle trace and changes nothing until then.
- The user's layout around a turned-off extension is kept: changes that cannot apply without it are written back as they were, and come back when it is turned on again (see [Layout](./layout.md)). Its own settings section, stored values, and key bindings in `keymap.json` are left untouched.
- A name that is not one of the application's extensions, or a value that is not `true` or `false`, logs a `WARN` and is ignored; the other entries still apply. A section that is not an object logs a `WARN` and leaves every extension on.
- An extension cannot be named `extensions`.

## Live Reload and Programmatic Writes

YARD checks `settings.json` once every second while the application runs. When the file changes, YARD re-reads it and notifies observers only for sections whose parsed JSON value actually changed. Removing `settings.json` resets sections back to their defaults.

Changes made from inside the application (such as choosing a theme through a picker) update `settings.json` through `yard_settings::write`:

- Re-reads `settings.json` from disk before changing it, or creates the file if it does not exist.
- Leaves malformed JSON files, non-object files, and non-object sections untouched (logging a `WARN`).
- Skips writing when the field already holds the requested value.
- Changes only the bytes of the edited value: comments, trailing commas, line endings, spacing, key order, other sections, and unknown keys stay byte for byte. Removing a value removes only its key and keeps the comments around it; a new value follows the file's indentation. A new file is two-space pretty-printed JSON with a trailing newline. The file is replaced atomically, then the change applies immediately.
- Makes the written bytes the watcher's new baseline, so a later change on disk is always seen, even one that puts back the bytes the file had before the write.
- Validates the write against the registered section: a writable field must exist in serialized `T::default()`, and the updated section must deserialize cleanly into `T`. Calling `write` for an unregistered section, unknown field, or value that fails decoding logs an `ERROR` and writes nothing.

For declaring and writing settings sections from Rust, see [Extensions](./building/extensions.md#settings-sections).

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `settings-register` | `section` | Registering a settings section |
| `settings-load` | `path` | Loading `settings.json` at startup |
| `settings-watch` | — | Starting the `settings.json` watcher |
| `settings-reload` | `path` | Reloading `settings.json` after external change or programmatic write |
| `settings-write` | `section`, `field` | Writing one field of a settings section |
