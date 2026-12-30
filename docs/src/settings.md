# Settings

<p><img src="images/tours/settings_tour.gif" alt="Settings: Increase the registered size setting twice and watch the displayed value update." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Settings</b>: Increase the registered size setting twice and watch the displayed value update.</sub></p>

Application and extension settings live in a single JSON file, `settings.json`, inside the application's config directory (see [Product Config](./building/product-config.md#application-directories)). Settings are organized into named top-level sections and reload automatically when the file changes.

The user changes settings inside the application, in Settings (Cmd+, on macOS, Ctrl+, on Windows and Linux, or the first item of the application menu), which the `settings_editor` extension provides. Settings opens as a tab. Its side bar holds the search field and the pages in groups (Preferences: General, Appearance, Accessibility, Shortcuts; System: Network, Extensions; then the application's own sections under its name); each page shows its sub-groups as framed cards of rows, with rarely used settings under "Advanced" ([settings-groups](./development/settings-groups.md)). A saved value that does not decode into its section's type, at any depth, is shown as invalid with a repair control; the published schema describes fields for the controls and tools and is not a second check. The file is the storage, not the interface: YARD never adds a `$schema` key to it, and the schema file it writes next to it is for developers and administrators.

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

### Renamed Fields

A section may rename a field and keep reading the user's file under the former name (`Settings::FIELD_ALIASES`, see [Extensions](./building/extensions.md#settings-sections)):

- A value saved under a former name applies to the field under its current name. When the current name is also in the file, it wins; when several former names are, the one the section lists first wins. A field locked by a managed policy stays locked under either name.
- Reading and reloading never write the file. The next time the user changes or resets that field in Settings, the former key is renamed in place: its position, its comments, and every other byte stay; other former names of the field are removed.
- A wrong value under a former name is reported by the name in the file, and only that field falls back to its default; repairing it removes the key.
- The published schema lists only current names.
- The diagnostic log has one `WARN` per section and former name per run, `section <section> field <old> was renamed to <new>`, never the value; the lifecycle trace has a `WARN` each time the section is read.

## Validation and Fallback

- If `settings.json` does not exist, every section uses its defaults.
- If `settings.json` is unreadable, invalid JSON (comments and trailing commas aside), not a JSON object, or has a duplicate key, YARD logs a `WARN` and uses defaults at startup (or keeps the previous valid values during a reload). The user is told, and can repair the file in the app (see [A Broken File](#a-broken-file)).
- If a field in a section does not decode into its type, YARD logs a `WARN` naming the section and the field (never the value) and uses that field's default; the other valid fields of the section, and all other sections, still apply, and valid fields can still be changed and reset. A section that is not a JSON object, or whose fields only fail together, falls back to defaults at startup (or keeps its previous value during a reload). Sections registered without serializable defaults (plain `register`) keep that whole-section fallback for any invalid field.
- Loading never calls `Settings::validate`: a saved value that decodes is applied as it is, and a type that needs a stricter rule enforces it in its own `Deserialize` or at write time.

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

YARD checks `settings.json` once every second while the application runs; the file is read off the UI thread. A read that was still running when the application wrote the file is dropped, so an in-app write never reloads itself, and a change made right after it (even putting back the old contents) is still seen. When the file changes, YARD re-reads it and notifies observers only for sections whose parsed JSON value actually changed. Removing `settings.json` resets sections back to their defaults.

Changes made from inside the application (such as choosing a theme through a picker) update `settings.json` through `yard_settings::write`. It returns a `Task<WriteOutcome>` (`Written`, `Unchanged`, or `Refused(reason)`) and never blocks the UI thread:

- Writes are queued and run one at a time, in the order they were made, on the background executor; a blocked disk does not stop drawing. Dropping the task does not cancel the write.
- The new value is published to the section's observers only once it is saved. A write that fails publishes nothing, so the application never shows a value that is not on disk.
- Quitting waits for the queued writes within the same limit as the other saves, and offers Retry or Quit Anyway when one fails or the limit passes. A write made after quitting has begun is refused as a failed write, with one `WARN`.

Each write:


- Re-reads `settings.json` from disk before changing it, or creates the file if it does not exist.
- Leaves malformed JSON files, non-object files, and non-object sections untouched (logging a `WARN`).
- Skips writing when the field already holds the requested value.
- Changes only the bytes of the edited value: comments, trailing commas, line endings, spacing, key order, other sections, and unknown keys stay byte for byte. Removing a value removes only its key and keeps the comments around it; a new value follows the file's indentation. A new file is two-space pretty-printed JSON with a trailing newline. The file is replaced atomically, then the change applies.
- Makes the written bytes the watcher's new baseline, so a later change on disk is always seen, even one that puts back the bytes the file had before the write.
- Validates the write against the registered section: a writable field must exist in serialized `T::default()`, and the edited field merged with the valid saved fields must decode into `T` and pass `Settings::validate`. An unrelated invalid field does not block the write, and its bytes stay on disk. Calling `write` for an unregistered section, unknown field, or value that fails decoding logs an `ERROR` and writes nothing; a value that fails `validate` is refused and nothing is written.

For declaring and writing settings sections from Rust, see [Extensions](./building/extensions.md#settings-sections).

## A Broken File

When `settings.json` cannot be read, the application says so and offers a repair, as Zed does with its "Invalid user settings file" notification:

- **A toast**, once the first window opens (or at once, when the file breaks while the application runs): `settings.json has an error at line 2, column 8. Your settings are not applied.`, with **Open file**, which opens the file in the system's app for it. The file name is the configured one. A file that is not UTF-8 has no position (`settings.json has an error. …`), and one that cannot be read at all says so (`settings.json cannot be read. …`). The toast closes after its usual time; it is shown again only when the error changes, and hidden when the file is fixed.
- **A warning on the Settings page**, at the top of every section, while the file is broken: the line and column, **Open file**, and **Reset file**. Changes made on the page are refused until the file is fixed, as before.
- **Reset file** asks first: **Confirm reset** and **Cancel** appear, with "The current file is kept as a backup beside it." On confirmation, on the background write queue, YARD reads the file again. If it is now valid, or gone, nothing is written ("settings.json no longer has an error. Nothing was changed."). Otherwise it copies the broken bytes to a new backup beside the configured path, `settings.json.bak`, or `settings.json.bak.2`, `.bak.3`, … when that name is taken (an existing file is never overwritten), syncs it, and only then replaces `settings.json` with `{}`, through a symbolic link and keeping the file's mode, as every write does. The message names the backup. If the backup cannot be written, or the file changed meanwhile, the reset is refused, the file is left as it was, no backup is left behind, and one `WARN` is logged.

From Rust, `yard_settings::file_problem(cx)` gives the current problem (`FileProblem::Parse` with the parser's kind, line, and column, or `FileProblem::Unreadable`), and observing the `SettingsFileProblem` global tells when it changes; it is set only when the problem changes. `yard_settings::reset_file(cx)` returns a `Task<FileResetOutcome>`: `Reset { backup }`, `Unchanged`, or `Refused(reason)`. The application installs the toast with `yard_shell::install_settings_notice(cx, path)`, which `yard_app` does at startup.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `settings-register` | `section` | Registering a settings section |
| `settings-load` | `path` | Loading `settings.json` at startup |
| `settings-watch` | — | Starting the `settings.json` watcher |
| `settings-reload` | `path` | Reloading `settings.json` after external change or programmatic write |
| `settings-write` | `section`, `field` | Writing one field of a settings section |
| `settings-repair` | `kind` (`field`, `section`, or `file`) | Repairing a bad field or section, or resetting a broken file. With `file`, DEBUG `backup written` and the result; no line names a path, a file, or its content |
