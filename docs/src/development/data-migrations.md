# data-migrations: saved files survive format changes

<p><img src="../images/tours/migrate_tour.gif" alt="A warning about saved files from a newer application version" width="960" /></p>
<p><sub><code>MIGRATE_TOUR=newer cargo run -p yard dev</code>: Start with saved files from a newer version and read the real warning toast. The newer files are left untouched.</sub></p>

YARD saves six kinds of JSON files for the user: `layout.json`, `layouts/<name>.json`, `session.json`, `window.json`, `state.json`, and `store/<extension>.json`. Each has `"version": 1`. Before this slice nothing read another version: a file from a newer version (after a downgrade) or a corrupt file was replaced by defaults, and the defaults were written over it:

- `session.json` within 100 ms of startup;
- `state.json` on quit;
- the others on their next save.

All six formats now go through `yard_migrate`: a newer, unreadable, or failed-migration file is left untouched and saving it is off for the run, and a corrupt file is moved to `<file>.corrupt.bak` before fresh defaults may be saved.

The rows that change the window's frame (#44, #53, #54) can change these formats. This slice makes every such change safe: an old file is migrated, with a backup, and a file YARD cannot read is never overwritten.

## Design

- **A version and a chain of steps per file,** as Zed's `migrator` does for settings and electron-store does with its `migrations`. Each step turns version `n` into `n + 1`, on the parsed JSON, in memory.
- **A backup before the first write** of a migrated file, as Zed's "Backup and Update" does.
- **Never overwrite what cannot be read.** `yard_data` already does this for the SQLite store (`DataError::Newer`), and this slice does the same for the JSON files.
- **The sources** are in the proposal and the research (`~/riso-codex/out/data-migrations-research.txt`).

## Step 1: `yard_migrate`

A new crate without GPUI, depending on `serde_json`, `yard_paths`, `log`, and `tracing`. It is built in `src/dev/` and promoted before step 2, because production parts may use only production code.

```rust
pub type MigrationStep = fn(&mut serde_json::Value) -> Result<(), String>;

pub struct Format {
    pub name: &'static str,                  // the file's name in logs, for example "layout"
    pub current: u64,                        // the version this build writes
    pub steps: &'static [MigrationStep],     // steps[0]: 1 -> 2, steps[k]: k+1 -> k+2
}

pub enum LoadStatus {
    Missing,
    Current,
    Migrated { from: u64, to: u64 },
    Newer { found: u64 },
    MigrationFailed { from: u64 },
    Corrupt,
    Unreadable,
}

pub struct Loaded<T> {
    pub value: Option<T>,
    pub status: LoadStatus,
    pub writable: bool,
}

pub fn load<T>(
    path: &Path,
    format: &Format,
    decode: impl FnOnce(serde_json::Value) -> Result<T, String>,
) -> Loaded<T>;
```

- **`Format`'s invariant:** `steps.len() == current - 1`. A format that breaks it is a programming error: it panics in debug builds. Step 2 adds a test that checks every real `Format` in the workspace.
- **What `load` does, in order:**
  1. **Missing:** a missing file is `Missing` and writable.
  2. **Unreadable:** an I/O error other than "not found" is `Unreadable`, not writable, and the file is untouched.
  3. **Corrupt:** content that is not JSON, or JSON without a whole-number `version` of at least 1, is `Corrupt`. The file is renamed to `<file>.corrupt.bak`, replacing an earlier one, and the result is writable, so the app saves fresh state from then on. If the rename fails, the result is not writable.
  4. **Newer:** a `version` above `current` is `Newer`, not writable, and the file is untouched.
  5. **Migrated:** a `version` below `current` runs the steps from that version, then sets `version` to `current`, then decodes.
     - If a step or the decode fails, the result is `MigrationFailed`, not writable, and the file and its folder are untouched.
     - On success, the original bytes are written to `<file>.v<from>.bak` (atomically, through `yard_paths`), and then the migrated file replaces the original, also atomically, but only if the original still holds the bytes that were loaded; otherwise the migrated value is used in memory and saving is off for the run. If `<file>.v<from>.bak` already exists, it is kept as it is. If the backup cannot be written, the original is not replaced: the value is still used, the result is not writable, and the next start tries again. If the backup is written but replacing the original fails, the result is `Migrated`, the value is still used, and the result is not writable.
  6. **Current:** a `version` equal to `current` decodes. A decode failure is `Corrupt`, as in 3.
- **One writer.** YARD runs one process per data folder, enforced by the profile lock ([data-folder-lock](./data-folder-lock.md)), so nothing else writes a backup between the check for an existing `.v<n>.bak` and the write. The backup is not published with a no-clobber rename.
- **Backups** sit beside the file and end in `.bak`, never `.json`, so code that lists `layouts/` or `store/` never mistakes one for a file. They are never pruned: a format changes rarely.

### Logging

- **`file-migrate{file, from, to}`** surrounds a migration, and only a migration: there is no group when nothing is migrated. Inside it:
  - `debug!("step applied")` with the step's versions;
  - `debug!("migrated")`.
- **`file-backup{file, backup}`** surrounds writing a backup.
- **Levels:**
  - `WARN` (`log::warn!`, once per load): a newer, corrupt, or unreadable file, or a backup that could not be written;
  - `ERROR`: a step that fails on a file of a real older version, or steps whose result does not decode. Either is a bug in shipped steps.
- **`file`** is the `Format`'s `name`, never a path inside the user's home. No line holds the file's content.
- **Writes go through `yard_paths::write_atomic`** and keep its own `file-write{path}` group, as every other file YARD writes does. Silencing it is not allowed: the trace must show the work.

### Tests

The tests use fixtures of each version, kept in the repository and never edited once shipped. They cover:

- each status, and the bytes on disk after each: the original, the backup, `.corrupt.bak`, and no temporary file left;
- a chain of three versions: `v1` and `v2` both reach `v3`, and a second load is `Current`, with no new backup;
- a step that fails halfway, and a decode that fails after the steps;
- a backup path that is blocked (a folder there);
- an existing `.v1.bak` that is not overwritten;
- the `Format` invariant;
- the logging groups and levels, in a test file of its own, run 20 times.

## Step 2: the saved files

Every loader below goes through `yard_migrate::load`, with `current = 1` and no steps, because no format changes in this slice. Every owner keeps `writable` and skips its saves while it is `false`: debounced saves, saves on change, and the flush on quit alike.

- **One save queue.** The session saver, the bounds tracker, the state file, and each extension's store save through one queue type in `yard_shell`, each with its own wait: 100 ms for the session and the bounds, and 300 ms with a 2 s cap during continuous changes for the state file and each store. One write runs at a time per file, and it writes the newest state.
- **A failed save stays pending.** A write that fails does not count as saved. The newest state stays pending and is written at the next change or by the flush on quit, for all four owners alike.

| File | Format | Owner of the saves |
|---|---|---|
| `layout.json`, `layouts/<name>.json` | `yard_layout::SAVED_FORMAT` | `yard_shell` layout saving, per path |
| `session.json` | `yard_shell` session format | the session saver |
| `window.json` | `yard_shell` window format | the bounds tracker |
| `state.json` | `yard_state::STATE_FORMAT` | the state file |
| `store/<extension>.json` | `yard_state::STORE_FORMAT` | each extension's store |

- **`session.json` embeds layout operations** without a version of their own. Its version moves with `yard_layout`'s: when `yard_layout` adds a step, the session format adds one that applies it to each embedded layer. A test pins this rule: the two formats' `current` are equal.
- **A skipped save** is an `INFO` inside the saver's group, `save skipped {file}`, logged once, not at every debounced save.
- **What stays as it is:** `settings.json` and `keymap.json` (written by the user, with no version; a renamed settings field or action keeps its former name instead, see [Renamed Fields](../settings.md#renamed-fields) and [Key Bindings](../key-bindings.md#precedence-and-validation)), `settings.schema.json` (regenerated), `themes/`, and `data.sqlite` (it has its own migrations).

### Telling the user

When any file loaded at startup is `Newer`, `MigrationFailed`, or `Unreadable`, the first window shows one warning toast, whatever the number of files. `data.sqlite` counts as one of these files when it cannot be opened ([data-store](./data-store.md)). It is opened at the first request, so its notice can come after the window is shown. There is one notice a run for all files together. Its text is "Some saved files are from a newer version or could not be read. They were left untouched." (`yard_shell` catalogs, English and Vietnamese). Its action is "Show folder", which reveals the data folder with `reveal_path`.

A migration that succeeded and a corrupt file set aside show nothing in the UI. They are in the logs.

### Tests

For each file, through `yard_test`'s `TestApp` where a window is needed:

- a `version: 99` file stays byte for byte after:
  - mutations that would save it;
  - debounced saves;
  - quitting;
- a corrupt file is moved to `.corrupt.bak`, and the app saves fresh state;
- a missing file behaves as today;
- one toast for two newer files, with its action;
- no toast for a corrupt file;
- the `session.json` and `yard_layout` versions are equal.

## Stages

- **Step 1:** `yard_migrate` is new and starts in `src/dev/`. It is reviewed, accepted, and promoted on its own.
- **Step 2** changes production parts in place:
  - `yard_layout/saved`, `yard_state/format`, `yard_state/store`;
  - `yard_shell/shell` (which owns `state.json`, the layouts, and the stores), `yard_shell/session`, and `yard_shell/window_bounds`;
  - the catalogs.

  They are stamped again after the review, by the standing approval.
- **The test extension `examples/migrate_tour`** writes files of a given version into a fresh home before startup, so the lead can watch what the running app does with each one. In `cargo run -p yard dev` it is the **Migrate** tab, with a **Run in its own window** button per case; with `MIGRATE_TOUR` set it runs as below.
- **How the tour runs early:** `yard_app/startup` has a crate-private `run_with_preparation(…, prepare)` that calls `prepare(product)` after tracing starts and before any saved file is read. Only the dev part `yard_app/tour` exposes it, as `yard_app::dev::run_with_preparation`, for `app/yard/src/dev/review.rs`. That dev part stays in dev: it serves tours and is never promoted.

## Not in this slice

- **Versioned migrations of `settings.json` and `keymap.json`.** A renamed field or action is read under its former name (#186), and a settings field is renamed in the file, in place, when the user next changes it. A change that a name table cannot express (a value that changes shape, a field split in two) waits for the first one an application needs.
- **A "Backup and Update" banner** in the settings editor, as Zed's.
- **Migrations of an extension's own keys** in `store/<extension>.json` (`Extension::migrate_store`).
- **`data.sqlite`,** which already migrates per extension.
