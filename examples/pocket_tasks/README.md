# Pocket Tasks

Run these commands from the workspace root.

- `cargo test -p pocket_tasks` runs the headless integration tests.
- `cargo test -p pocket_tasks_extension` builds the extension's test targets. The extension currently has zero test cases of its own.
- `cargo run -p pocket_tasks` opens the app.

`product.toml` defines the app's identity, and `src/startup.rs` registers the tasks extension. The example follows the [application template](../../docs/src/getting-started.md) and the [Extensions guide](../../docs/src/building/extensions.md).

Keep your own application in `app/<name>/` and its extensions in `app/<name>/extensions/`. YARD owns `examples/`.

| Feature | Guide |
| --- | --- |
| Task entry, list, and toolbar | [Inputs and lists](../../docs/src/building/ui-kit/inputs-and-lists.md), [Form controls](../../docs/src/building/ui-kit/form-controls.md), and [UI design rules](../../docs/src/development/ui-design-rules.md) |
| SQLite migration, reads, and writes | [Storing Data](../../docs/src/building/storing-data.md) |
| `Show completed tasks` in Settings, applied live | [Settings sections](../../docs/src/building/extensions.md#settings-sections) |
| English and Vietnamese UI and menus | [Translations](../../docs/src/building/translations.md) |
| Unsaved drafts and the close prompt | [Windows and Quitting](../../docs/src/building/windows-and-quitting.md) |
| Show and Quit actions in the tray | [The Tray Icon](../../docs/src/building/tray.md) |
| Operation traces and headless tests | [Logging](../../docs/src/building/logging.md) and [Testing an Extension](../../docs/src/building/testing.md) |

The task list lives in the app's `data.sqlite`. Open Settings (Cmd+, or Ctrl+,, or the first item of the application menu) and turn off `Show completed tasks` to hide completed tasks under every filter. The change applies while the app is open.

Each write reads the entire list back inside its transaction so the panel gets a consistent snapshot. That keeps the code simple for a small list. As the list grows, reading and decoding every row increases the time the write transaction stays open.

On Linux, the tray icon requires a desktop with a StatusNotifier host and watcher. When the tray is unavailable, use the app window and menus.
